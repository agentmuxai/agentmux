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

use super::read::{check_graph, graph_of, payload_fields, trigger_fields_of};
use super::{find, text, AppState, DroneDefinition};
use crate::backend::job_templates as jt;
use crate::drone::access::DroneAccessStore;
use crate::drone::check::Report;
use crate::drone::payload_schema::by_hand_fields;
use crate::backend::storage::drone_store::DroneStore;
use crate::drone::types::{DroneGraph, DroneTrigger, NodePosition};
use crate::drone::versions::{graph_hash, revision_of, DroneVersionStore};
use crate::server::drone_handlers::{delete_drone_as, upsert_drone_as, DeleteDroneReq};
use crate::server::drone_template_handlers::{build, MakeDroneReq};

/// One author's change at a time: `update` and `delete` read the revision and write in one step, so two changes made from the
/// same revision cannot both win.
pub(crate) static CHANGING: Mutex<()> = Mutex::new(());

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

/// A step on this computer is for a native agent, on a drone nothing outside this computer starts (`drone_host_run`).
fn refuse_host_run(state: &AppState, graph: &DroneGraph, agent: &str, triggers: &[DroneTrigger]) -> Result<(), String> {
    let outside = crate::drone::executor::blocks::run_host::starts_outside(triggers);
    match crate::server::drone_host_run::refusal_for_save(state, agent, graph, outside) {
        Some(why) => Err(format!("INVALID_ARG: the graph was not saved: {why}")),
        None => Ok(()),
    }
}

/// A step on this computer does not run in a called drone, so a graph that calls one is not saved.
fn refuse_host_call(state: &AppState, graph: &DroneGraph) -> Result<(), String> {
    match crate::server::drone_host_run::refusal_for_calls(state, graph) {
        Some(why) => Err(format!("INVALID_ARG: the graph was not saved: {why}")),
        None => Ok(()),
    }
}

/// A container agent gives a Run step only host folders inside its own mounts (`run_mounts::inside_folders`).
fn refuse_foreign_folders(state: &AppState, graph: &DroneGraph, agent: &str) -> Result<(), String> {
    crate::drone::executor::blocks::run_mounts::check_graph_author(state, agent, graph).map_err(|e| format!("INVALID_ARG: the graph was not saved: {e}"))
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
    v["revision"] = json!(revision_of(&drone));
    v["nodes"] = json!(drone.graph.nodes.len());
    v["triggers"] = serde_json::to_value(drone.triggers()).unwrap_or(Value::Array(vec![]));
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

/// Authorship of triggers comes from the caller (an existing trigger keeps its stored author); the body cannot claim
/// another agent's identity.
fn sanitize_triggers(mut list: Vec<DroneTrigger>, who: (&str, &str), previous: &[DroneTrigger]) -> Vec<DroneTrigger> {
    let recorded = saved_by(who.1);
    for t in &mut list {
        let prev = (!t.id.trim().is_empty()).then(|| previous.iter().find(|p| p.id == t.id)).flatten();
        match prev {
            Some(p) => {
                t.created_by = p.created_by.clone();
                t.created_by_uid = p.created_by_uid.clone();
                t.owner = p.owner.clone();
            }
            None => {
                t.created_by = who.1.to_string();
                t.created_by_uid = who.0.to_string();
                t.owner = who.0.to_string();
            }
        }
        t.last_written_by = recorded.clone();
    }
    list
}

/// What an enabled trigger on an agent-saved drone has to pass: the graph may not spend (Agent/spawn/calls) through a
/// trigger, its first run of a graph that reaches outside/reads a credential still needs the person (or their earlier
/// approval of this graph), and its caps are clamped like a Schedule trigger's.
fn check_enabled_triggers(state: &AppState, who: (&str, &str), drone: &mut DroneDefinition) -> Result<(), String> {
    // What is checked is what would be saved, not what was sent: a save keeps the stored `enabled` of a trigger whose
    // definition is unchanged.
    let mut saved = drone.clone();
    // A new drone gets its id when it is saved, and a trigger is checked against one: any unused id does here.
    if saved.id.is_empty() {
        saved.id = uuid::Uuid::new_v4().to_string();
    }
    crate::server::drone_triggers::normalize(state, &mut saved, &saved_by(who.1))?;
    drone.triggers = saved.triggers;
    if !drone.triggers().iter().any(|t| t.enabled) {
        return Ok(());
    }
    let stored_drone = match drone.id.is_empty() {
        true => None,
        false => state.id_store.drone_get(&drone.id).map_err(|e| format!("drone: {e}"))?,
    };
    let stored: Vec<DroneTrigger> = stored_drone.as_ref().map(|d| d.triggers().to_vec()).unwrap_or_default();
    if let Some(why) = crate::server::drone_agent::why_spends(state, drone) {
        return Err(format!(
            "FORBIDDEN: a drone an agent made doesn't run yet ({why}); remove the Agent or spawn step, or leave the trigger paused (pause one that is already on first: an update keeps it on)"
        ));
    }
    let approved = !drone.id.is_empty() && state.id_store.approval_has(&drone.id, who.0, &graph_hash(&drone.graph)).unwrap_or(false);
    if !approved {
        if let Some(why) = crate::server::drone_agent::why_not_fireable(drone) {
            if drone.triggers().iter().any(|t| t.enabled && t.kind != "manual") {
                return Err(format!(
                    "FORBIDDEN: an enabled trigger can't start this drone yet because {why}; the person creates triggers on such a drone from its When to run editor, or run it once with Drone fire so the person can let this graph run"
                ));
            }
        }
    }
    let origin = crate::server::job_caps::Origin { from_host: false, confirm_no_cost: false, confirm_turn_on: false };
    let drone_id = drone.id.clone();
    if let Some(list) = drone.triggers.as_mut() {
        for t in list.iter_mut() {
            if !t.enabled || t.kind == "manual" {
                continue;
            }
            let mut def = t.to_job_definition(&drone_id);
            if def.owner.trim().is_empty() {
                def.owner = t.created_by_uid.clone();
            }
            // A step that messages or starts an agent whose runs report no cost needs the person, as a job would.
            let was_on = stored_drone
                .as_ref()
                .filter(|_| stored.iter().any(|p| p.id == t.id && p.enabled && p.kind != "manual"))
                .map(|d| &d.graph);
            if let Some(why) = crate::server::job_caps::no_cost_refusal(state, &def, &drone.graph, was_on) {
                return Err(format!("FORBIDDEN: {why}. Or leave the trigger off (pause one that is already on first: an update keeps it on)"));
            }
            // Caps the stored trigger already has are kept; a save by an agent raises none.
            let before = stored.iter().find(|p| p.id == t.id).map(|p| p.to_job_definition(&drone_id));
            match crate::server::job_caps::apply_rules(state, &mut def, before.as_ref(), origin) {
                Ok(_) => t.policy = def.policy,
                Err((status, axum::Json(v))) => {
                    let why = v.get("error").and_then(Value::as_str).unwrap_or("the spending caps refuse this trigger");
                    return Err(format!("{}: {why}", if status.is_client_error() { "FORBIDDEN" } else { "CONFLICT" }));
                }
            }
        }
    }
    Ok(())
}

/// Whether `next` would run otherwise than `current`: another graph, or triggers that are not the same ones.
fn runs_differently(current: &DroneDefinition, next: &DroneDefinition) -> bool {
    let triggers = |d: &DroneDefinition| d.triggers().iter().map(|t| (t.id.clone(), t.revision_value())).collect::<Vec<_>>();
    graph_hash(&current.graph) != graph_hash(&next.graph) || triggers(current) != triggers(next)
}

/// `triggers` as a create or update body carries it: absent means "not sent" (an update keeps the stored ones).
fn triggers_of(body: &Value) -> Result<Option<Vec<crate::drone::types::DroneTrigger>>, String> {
    match body.get("triggers") {
        None => Ok(None),
        Some(Value::Null) => Ok(None),
        Some(v) => serde_json::from_value::<Vec<crate::drone::types::DroneTrigger>>(v.clone())
            .map(Some)
            .map_err(|e| format!("INVALID_ARG: triggers: {e}")),
    }
}

fn create_with(state: &AppState, who: (&str, &str), body: &Value, templates: Option<&jt::JobTemplates>) -> Result<Value, String> {
    let name_given = text(body, "name");
    let template = text(body, "template");
    let want_triggers = triggers_of(body)?;
    let mut drone = if template.is_empty() {
        if name_given.is_empty() {
            return Err("INVALID_ARG: create needs `name`".to_string());
        }
        let graph = graph_of(body)?.ok_or("INVALID_ARG: create needs `graph` (or `template` and `params`)")?;
        DroneDefinition { id: String::new(), name: name_given.clone(), description: text(body, "description"), graph, viewport: Default::default(), triggers: None, created_at: 0, updated_at: 0 }
    } else {
        let svc = templates.ok_or("the drone templates aren't available on this AgentMux")?;
        let params: Map<String, Value> = match body.get("params") {
            None | Some(Value::Null) => Map::new(),
            Some(Value::Object(m)) => m.clone(),
            Some(_) => return Err("INVALID_ARG: params is an object of the template's settings".to_string()),
        };
        let req = MakeDroneReq { id: template.clone(), version: None, params, name: Some(name_given.clone()).filter(|n| !n.is_empty()), fill_on_canvas: None };
        let (mut drone, _version, _hash) = build(svc, &req).map_err(|e| format!("INVALID_ARG: {e}"))?;
        // The template's triggers come paused: turning one on is a change of its own, checked as one.
        drone.triggers.iter_mut().flatten().for_each(|t| t.enabled = false);
        drone
    };
    // Authorship of triggers always comes from the caller, never from the request body.
    let chosen = match want_triggers {
        Some(list) => list,
        None => drone.triggers().to_vec(),
    };
    drone.triggers = Some(sanitize_triggers(chosen, who, &[]));
    if let Some(other) = name_taken(state, &drone.name, "") {
        return Err(format!("INVALID_ARG: a drone named {:?} exists already (id {other}); a name picks one drone, so choose another", drone.name));
    }
    refuse_host_run(state, &drone.graph, who.1, drone.triggers())?;
    refuse_host_call(state, &drone.graph)?;
    refuse_foreign_folders(state, &drone.graph, who.1)?;
    refuse_unusable_vault(state, &drone.graph, who.1)?;
    let fields = match trigger_fields_of(body)? {
        Some(f) => f,
        None if !drone.triggers().is_empty() => crate::server::drone_payload::fields_from_triggers(drone.triggers()),
        None => by_hand_fields(),
    };
    let report = check_graph(state, &drone.graph, &fields, None);
    if !report.ok() {
        return Err(refused(&report));
    }
    check_enabled_triggers(state, who, &mut drone)?;
    lay_out(&mut drone.graph);
    let saved = upsert_drone_as(state, drone, &saved_by(who.1))?;
    Ok(saved_answer(&saved, &report))
}

/// Whether the agent made this drone or was given it: its change is made at once. Any other asks the person first, and the
/// answer says whose it is.
fn may_change(state: &AppState, who: (&str, &str), drone: &DroneDefinition) -> Result<Result<(), String>, String> {
    let access = state.id_store.access_get(&drone.id).map_err(|e| format!("drone: {e}"))?;
    if access.allows(who.1) {
        return Ok(Ok(()));
    }
    Ok(Err(if access.owner.is_empty() { "a person".to_string() } else { access.owner.clone() }))
}

/// The nodes in a list, for the notice: at most ten.
fn some(nodes: &[String]) -> String {
    let shown: Vec<&str> = nodes.iter().take(10).map(|s| s.as_str()).collect();
    format!("{}{}", shown.join(", "), if nodes.len() > 10 { format!(" +{} more", nodes.len() - 10) } else { String::new() })
}

/// A node as the notice names it: its id and its kind, as in `n3 (api)`; a node whose kind changed shows both, `n3 (api -> run)`.
fn named(id: &str, before: Option<&Value>, after: Option<&Value>) -> String {
    let kind = |d: Option<&Value>| d.and_then(|d| d.get("kind")).and_then(Value::as_str).unwrap_or("?").to_string();
    let (was, now) = (kind(before), kind(after));
    match (before, after) {
        (Some(_), Some(_)) if was != now => format!("{id} ({was} -> {now})"),
        (Some(_), None) => format!("{id} ({was})"),
        _ => format!("{id} ({now})"),
    }
}

/// A trigger as the notice names it: its name (or id) and its kind.
fn trigger_named(t: &DroneTrigger) -> String {
    format!("{} ({})", if t.name.trim().is_empty() { &t.id } else { &t.name }, t.kind)
}

/// The fields of a trigger's definition that differ.
fn changed_fields(before: &DroneTrigger, after: &DroneTrigger) -> Vec<String> {
    let (a, b) = (before.revision_value(), after.revision_value());
    let keys: std::collections::BTreeSet<&String> = [&a, &b].iter().filter_map(|v| v.as_object()).flat_map(|m| m.keys()).collect();
    keys.into_iter().filter(|k| a.get(k.as_str()) != b.get(k.as_str())).cloned().collect()
}

/// The part of the notice about name, description and triggers; empty when none of them differs.
fn other_changes(current: &DroneDefinition, next: &DroneDefinition) -> String {
    let mut said = String::new();
    if current.name != next.name {
        said.push_str(&format!("; name: {:?} -> {:?}", current.name, next.name));
    }
    if current.description != next.description {
        said.push_str("; description changed");
    }
    let (old, new) = (current.triggers(), next.triggers());
    let added: Vec<String> = new.iter().filter(|t| !old.iter().any(|o| o.id == t.id)).map(trigger_named).collect();
    let removed: Vec<String> = old.iter().filter(|o| !new.iter().any(|t| t.id == o.id)).map(trigger_named).collect();
    let changed: Vec<String> = new
        .iter()
        .filter_map(|t| {
            let fields = changed_fields(old.iter().find(|o| o.id == t.id)?, t);
            (!fields.is_empty()).then(|| format!("{}: {}", trigger_named(t), fields.join(", ")))
        })
        .collect();
    if !(added.is_empty() && removed.is_empty() && changed.is_empty()) {
        said.push_str(&format!("; triggers added: [{}], removed: [{}], changed: [{}]", some(&added), some(&removed), some(&changed)));
    }
    said
}

/// What a change by an agent to a drone of `owner`'s says in the notice: whose it is, which nodes differ, each with its
/// kind, and what differs in its name, description and triggers.
fn change_summary(drone: &DroneDefinition, next: Option<&DroneDefinition>, owner: &str, agent: &str) -> String {
    let Some(next) = next else { return format!("{agent} would delete {:?}, made by {owner}", drone.name) };
    let by_id = |g: &DroneGraph| g.nodes.iter().map(|n| (n.id.clone(), n.data.clone())).collect::<std::collections::BTreeMap<_, _>>();
    let (a, b) = (by_id(&drone.graph), by_id(&next.graph));
    let added: Vec<String> = b.iter().filter(|(k, _)| !a.contains_key(*k)).map(|(k, v)| named(k, None, Some(v))).collect();
    let removed: Vec<String> = a.iter().filter(|(k, _)| !b.contains_key(*k)).map(|(k, v)| named(k, Some(v), None)).collect();
    let changed: Vec<String> = a.iter().filter_map(|(k, v)| b.get(k).filter(|w| *w != v).map(|w| named(k, Some(v), Some(w)))).collect();
    format!(
        "{agent} would change {:?}, made by {owner}; nodes added: [{}], removed: [{}], changed: [{}]{}",
        drone.name,
        some(&added),
        some(&removed),
        some(&changed),
        other_changes(drone, next)
    )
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
pub(super) async fn update(state: &AppState, who: (&str, &str), body: &Value) -> Result<Value, String> {
    let drone = find(state, body)?;
    let owner = may_change(state, who, &drone)?.err();
    let expected = expected_revision(body)?;
    let new_name = text(body, "name");
    let new_description = body.get("description").and_then(Value::as_str).map(|s| s.trim().to_string());
    let new_graph = graph_of(body)?;
    let requested_triggers = triggers_of(body)?;
    if new_name.is_empty() && new_description.is_none() && new_graph.is_none() && requested_triggers.is_none() {
        return Err("INVALID_ARG: update changes at least one of name, description, graph or triggers".to_string());
    }
    let triggers_changed = requested_triggers.is_some();
    let graph_changed = new_graph.is_some();
    let (drone, next) = {
    let _one_at_a_time = CHANGING.lock().unwrap_or_else(|e| e.into_inner());
    // Read again under the lock: the drone the revision is compared with is the one that is saved over.
    let drone = find(state, body)?;
    let current = revision_of(&drone);
    if current != expected {
        return Err(conflict(state, &drone, &current, new_graph.as_ref()));
    }
    if !new_name.is_empty() {
        if let Some(other) = name_taken(state, &new_name, &drone.id) {
            return Err(format!("INVALID_ARG: a drone named {new_name:?} exists already (id {other}); choose another name"));
        }
    }
    let new_triggers = requested_triggers.map(|list| sanitize_triggers(list, who, drone.triggers()));
    let mut next = drone.clone();
    if !new_name.is_empty() {
        next.name = new_name;
    }
    if let Some(d) = new_description {
        next.description = d;
    }
    if let Some(t) = new_triggers {
        next.triggers = Some(t);
    }
    // The graph as it stays is held to it too: when a drone with a step on this computer runs is part of the step.
    if new_graph.is_none() {
        refuse_host_run(state, &next.graph, who.1, next.triggers())?;
    }
    let report = match new_graph {
        Some(mut graph) => {
            refuse_host_run(state, &graph, who.1, next.triggers())?;
            refuse_host_call(state, &graph)?;
            refuse_foreign_folders(state, &graph, who.1)?;
            refuse_unusable_vault(state, &graph, who.1)?;
            let fields = match trigger_fields_of(body)? {
                Some(f) => f,
                None if triggers_changed => crate::server::drone_payload::fields_from_triggers(next.triggers()),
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
    if owner.is_none() {
        if triggers_changed || graph_changed {
            check_enabled_triggers(state, who, &mut next)?;
        }
        let saved = upsert_drone_as(state, next, &saved_by(who.1))?;
        return Ok(saved_answer(&saved, &report));
    }
    // The person is not asked about a change that would be refused when the countdown ends.
    if runs_differently(&drone, &next) {
        check_enabled_triggers(state, who, &mut next)?;
    }
    (drone, next)
    };
    // Not the agent's drone: the person is asked, and the change is made when the countdown ends unstopped.
    let owner = owner.unwrap_or_default();
    let summary = change_summary(&drone, Some(&next), &owner, who.1);
    let (base, proposed) = (revision_of(&drone), revision_of(&next));
    crate::server::drone_fire::ask_change(state, who, &drone, (crate::server::drone_fire::Change::Update(Box::new(next)), summary), &base, &proposed).await
}

/// `delete`: a drone with no run going. Its triggers are removed with it; the recorded runs stay.
pub(super) async fn delete(state: &AppState, who: (&str, &str), body: &Value) -> Result<Value, String> {
    let drone = find(state, body)?;
    let owner = may_change(state, who, &drone)?.err();
    let expected = expected_revision(body)?;
    let drone = {
        let _one_at_a_time = CHANGING.lock().unwrap_or_else(|e| e.into_inner());
        let drone = find(state, body)?;
        let current = revision_of(&drone);
        if current != expected {
            return Err(conflict(state, &drone, &current, None));
        }
        refuse_if_in_use(state, &drone)?;
        if owner.is_none() {
            let removed: Vec<String> = drone.triggers().iter().map(|t| t.name.clone()).collect();
            let deleted = delete_drone_as(state, DeleteDroneReq { id: drone.id.clone() }, &saved_by(who.1))?;
            return Ok(json!({ "deleted": deleted.deleted, "drone_id": drone.id, "name": drone.name, "triggers_removed": removed }));
        }
        drone
    };
    let summary = change_summary(&drone, None, &owner.unwrap_or_default(), who.1);
    let base = revision_of(&drone);
    crate::server::drone_fire::ask_change(state, who, &drone, (crate::server::drone_fire::Change::Delete, summary), &base, &base).await
}

/// A drone with a run going is not deleted from under it; its triggers are the drone's own and go with it.
fn refuse_if_in_use(state: &AppState, drone: &DroneDefinition) -> Result<(), String> {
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
    Ok(())
}

/// The countdown of a change ended unstopped: make it, if the drone is still as the agent read it and what it reads and checks
/// still holds. Recorded as the agent. Says what was done.
pub(super) fn apply_change(state: &AppState, slug: &str, drone: &DroneDefinition, base_revision: &str, change: &crate::server::drone_fire::Change) -> Result<String, String> {
    use crate::server::drone_fire::Change;
    let _one_at_a_time = CHANGING.lock().unwrap_or_else(|e| e.into_inner());
    let current = revision_of(&drone);
    if current != base_revision {
        return Err(format!("{:?} changed while the request waited, so it is not what the person saw; read it again and ask again", drone.name));
    }
    match change {
        Change::Update(next) => {
            refuse_host_run(state, &next.graph, slug, next.triggers())?;
            if graph_hash(&next.graph) != graph_hash(&drone.graph) {
                refuse_host_call(state, &next.graph)?;
            }
            refuse_foreign_folders(state, &next.graph, slug)?;
            refuse_unusable_vault(state, &next.graph, slug)?;
            let report = check_graph(state, &next.graph, &payload_fields(state, &drone.id), Some(&drone.id));
            if !report.ok() {
                return Err(refused(&report));
            }
            if let Some(other) = name_taken(state, &next.name, &drone.id) {
                return Err(format!("a drone named {:?} exists already (id {other})", next.name));
            }
            let mut next = (**next).clone();
            if runs_differently(drone, &next) {
                let uid = state
                    .mstore
                    .agent_def_list()
                    .map_err(|e| format!("drone: {e}"))?
                    .into_iter()
                    .find(|d| d.slug.eq_ignore_ascii_case(slug))
                    .map(|d| d.id)
                    .unwrap_or_default();
                check_enabled_triggers(state, (&uid, slug), &mut next)?;
            }
            let saved = upsert_drone_as(state, next, &saved_by(slug))?;
            Ok(format!("{:?} was changed as you asked (revision {}).", saved.name, revision_of(&saved)))
        }
        Change::Delete => {
            refuse_if_in_use(state, drone)?;
            delete_drone_as(state, DeleteDroneReq { id: drone.id.clone() }, &saved_by(slug))?;
            Ok(format!("{:?} was deleted as you asked.", drone.name))
        }
    }
}

#[cfg(test)]
#[path = "drone_agent_write_tests.rs"]
mod tests;
