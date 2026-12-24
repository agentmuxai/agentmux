// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
//! A factory plan: the shape a template and an agent's inline plan share
//! (docs/specs/SPEC_FACTORY_MUXAPI_TEMPLATES_AND_FIRST_RUN_2026_12_20.md §3.1, §4.1).
//!
//! A plan names the board's stages (the eight task sources regrouped into 2 to 8 columns), the gates
//! of the flow, and the seats that work it. It is data only: the server never interprets prose. Every rule is checked
//! by [`validate`] before anything is written, and a plan that breaks one is refused with the reasons,
//! never repaired. The stage rules are the Kanban's own: the plan's stage set is checked by the validator
//! `Tasks board_edit` uses, not a copy of it.
//!
//! The document mirrors the Open Factory Spec mapping of §4.1 (stages and gates of the blueprint, workers with a
//! seat and a suggested model) in one JSON document: this build reads JSON, and the loader keeps to the keys
//! below and ignores any it does not know, so an Open Factory Spec tree can be read into a [`Plan`] later without
//! changing the checks.

use std::collections::HashSet;

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::backend::storage::work_board_stages::{self as stages, Stage, StageSet, SOURCES};
use crate::backend::storage::work_factory::FactoryRecord;

/// The only plan version this build reads.
pub const PLAN_SCHEMA_VERSION: &str = "0.1";
/// The most gates a plan has.
pub const MAX_GATES: usize = 12;
/// The most seats a plan staffs.
pub const MAX_WORKERS: usize = 12;
/// The longest name of a factory, in characters.
pub const MAX_NAME: usize = 60;
/// The longest seat name and gate id.
const MAX_ID: usize = 24;
/// The gates the Kanban computes from its own tasks; a gate that needs no mark must be one of these.
pub const COMPUTED_GATES: [&str; 4] = ["spec-approval", "checks", "review", "merge-queue"];
/// Who attests a gate.
pub const WHO: [&str; 3] = ["computed", "agent", "person"];
/// What a gate waits on.
pub const NEEDS: [&str; 2] = ["computed", "marks"];
/// When a mark on a gate stops counting.
pub const RESETS_ON: [&str; 3] = ["new_head", "new_evidence", "none"];
/// What a `change` patch may carry.
pub const PATCH_KEYS: [&str; 6] = ["name", "stages", "edges", "gates", "workers", "limits"];
/// The kinds of edge the graph draws.
pub const EDGE_KINDS: [&str; 2] = ["flow", "spec-to-build"];

fn one() -> i64 {
    1
}

/// One stage of the board, with the seat that works it and its limits.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct PlanStage {
    pub id: String,
    pub name: String,
    pub colour: String,
    /// The task sources it shows.
    pub takes: Vec<String>,
    /// The seat that works this stage, one of the plan's workers.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub seat: Option<String>,
    /// Advisory work-in-progress limit.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub wip: Option<i64>,
    /// How long a task may sit here before it counts as old, in seconds.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub age_limit_s: Option<i64>,
    /// Whether the limit refuses instead of warning.
    #[serde(default)]
    pub enforce: bool,
}

/// An edge of the graph, between two sources.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PlanEdge {
    pub from: String,
    pub to: String,
    #[serde(default = "flow_kind")]
    pub kind: String,
}

fn flow_kind() -> String {
    "flow".to_string()
}

/// A gate: a point after a source where the flow waits on a rule.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct PlanGate {
    pub id: String,
    #[serde(default)]
    pub label: String,
    /// The source it comes after.
    pub after: String,
    /// `computed`, `agent` or `person`: who attests it.
    #[serde(default)]
    pub who: String,
    /// `computed` (the Kanban counts it) or `marks` (an attested mark).
    #[serde(default)]
    pub needs: String,
    /// `new_head` (a new pull request head clears the mark), `new_evidence` (the gate takes only a mark given for
    /// the card's evidence hash, and a new hash undoes it) or `none`.
    #[serde(default)]
    pub resets_on: String,
    /// The agents (ids or slugs), and the drones at one graph version ([`drone_name`]), that may mark a gate an agent
    /// attests; empty: any agent that can see the board, and no drone.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub by: Vec<String>,
}

/// A seat the factory staffs.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct PlanWorker {
    pub seat: String,
    #[serde(default)]
    pub harness: String,
    /// A suggestion: it is recorded and never forced.
    #[serde(default)]
    pub suggested_model: String,
    /// What the agent in this seat is told to do.
    #[serde(default)]
    pub instructions: String,
}

/// The whole plan.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct Plan {
    #[serde(rename = "schemaVersion", default)]
    pub schema_version: String,
    /// The template id (`software`), empty for an agent's inline plan.
    #[serde(default)]
    pub id: String,
    #[serde(default = "one")]
    pub version: i64,
    /// The label the first-run offer shows (`Software`).
    #[serde(rename = "type", default)]
    pub type_label: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub description: String,
    /// A listed plan whose staffing is off (legacy porting).
    #[serde(default)]
    pub preview: bool,
    #[serde(default)]
    pub stages: Vec<PlanStage>,
    /// Empty means the standard flow of the eight sources.
    #[serde(default)]
    pub edges: Vec<PlanEdge>,
    #[serde(default)]
    pub gates: Vec<PlanGate>,
    #[serde(default)]
    pub workers: Vec<PlanWorker>,
}

/// The standard flow: backlog, research, specd, progress, review, merged, released (needs is an overlay).
pub fn default_edges() -> Vec<PlanEdge> {
    let edge = |from: &str, to: &str, kind: &str| PlanEdge { from: from.into(), to: to.into(), kind: kind.into() };
    vec![
        edge("backlog", "research", "flow"),
        edge("research", "specd", "flow"),
        edge("specd", "progress", "spec-to-build"),
        edge("progress", "review", "flow"),
        edge("review", "merged", "flow"),
        edge("merged", "released", "flow"),
    ]
}

fn word_ok(s: &str) -> bool {
    !s.is_empty() && s.chars().count() <= MAX_ID && s.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
}

impl Plan {
    /// The board's stage set this plan describes, trimmed like the Kanban trims one.
    pub fn stage_set(&self) -> StageSet {
        let set = StageSet {
            version: stages::STAGES_VERSION,
            stages: self
                .stages
                .iter()
                .map(|s| Stage { id: s.id.clone(), name: s.name.clone(), colour: s.colour.clone(), takes: s.takes.clone(), kinds: Vec::new() })
                .collect(),
        };
        stages::clean(set)
    }

    /// The edges the graph draws.
    pub fn edges_or_default(&self) -> Vec<PlanEdge> {
        if self.edges.is_empty() { default_edges() } else { self.edges.clone() }
    }

    /// A gate's fields with the defaults filled in: an agent attests it with a mark that no new head clears.
    pub fn gate_filled(g: &PlanGate) -> PlanGate {
        let pick = |v: &str, d: &str| if v.trim().is_empty() { d.to_string() } else { v.trim().to_string() };
        PlanGate {
            id: g.id.trim().to_string(),
            label: if g.label.trim().is_empty() { g.id.trim().to_string() } else { g.label.trim().to_string() },
            after: g.after.trim().to_string(),
            who: pick(&g.who, "agent"),
            needs: pick(&g.needs, "marks"),
            resets_on: pick(&g.resets_on, "none"),
            by: g.by.iter().map(|a| a.trim().to_string()).filter(|a| !a.is_empty()).collect(),
        }
    }

    /// The graph the Factory pane reads: one node per source, the edges, and the gates after their sources.
    /// A gate the Kanban computes is tracked from the start; one that waits on a mark is tracked once a mark exists.
    pub fn graph_json(&self) -> Value {
        let nodes: Vec<Value> = SOURCES.iter().map(|s| json!({ "id": s, "stage": s })).collect();
        let edges: Vec<Value> = self.edges_or_default().iter().map(|e| json!({ "from": e.from, "to": e.to, "kind": e.kind })).collect();
        let gates: Vec<Value> = self
            .gates
            .iter()
            .map(Plan::gate_filled)
            .map(|g| {
                let mut gate = json!({
                    "id": g.id,
                    "label": g.label,
                    "after": g.after,
                    "tracked": g.needs == "computed",
                    "who": g.who,
                    "needs": g.needs,
                    "resets_on": g.resets_on,
                });
                if !g.by.is_empty() {
                    gate["by"] = json!(g.by);
                }
                gate
            })
            .collect();
        json!({ "nodes": nodes, "edges": edges, "gates": gates })
    }

    /// The document a board's factory record keeps.
    pub fn record_json(&self) -> Value {
        self.record_json_over(&Value::Null)
    }

    /// The record document with this plan's parts written over `old`: what a change keeps of the record
    /// (the agents the factory created, the seats it set) stays, and the plan's own parts are replaced.
    pub fn record_json_over(&self, old: &Value) -> Value {
        let stages: Vec<Value> = self
            .stages
            .iter()
            .map(|s| json!({ "id": s.id.trim(), "seat": s.seat, "wip": s.wip, "age_limit_s": s.age_limit_s, "enforce": s.enforce }))
            .collect();
        let mut doc = match old {
            Value::Object(_) => old.clone(),
            _ => json!({ "created_agents": [], "seats_set": [] }),
        };
        doc["name"] = json!(self.name);
        doc["type"] = json!(self.type_label);
        doc["stages"] = json!(stages);
        doc["graph"] = self.graph_json();
        doc["staffing"] = json!(self.workers);
        doc
    }

    /// The plan a board has now: its stage set, with the record's per-stage seat and limits, graph and staffing.
    /// This is what `export` returns, and what a `change` patches.
    pub fn from_board(name: &str, set: &StageSet, rec: &FactoryRecord) -> Plan {
        let doc = &rec.record;
        let extra = |id: &str| doc["stages"].as_array().and_then(|a| a.iter().find(|s| s["id"] == id));
        let stages = set
            .stages
            .iter()
            .map(|s| {
                let e = extra(&s.id);
                PlanStage {
                    id: s.id.clone(),
                    name: s.name.clone(),
                    colour: s.colour.clone(),
                    takes: s.takes.clone(),
                    seat: e.and_then(|e| e["seat"].as_str()).map(String::from),
                    wip: e.and_then(|e| e["wip"].as_i64()),
                    age_limit_s: e.and_then(|e| e["age_limit_s"].as_i64()),
                    enforce: e.and_then(|e| e["enforce"].as_bool()).unwrap_or(false),
                }
            })
            .collect();
        let text = |v: &Value, key: &str| v[key].as_str().unwrap_or_default().to_string();
        let edges = doc["graph"]["edges"]
            .as_array()
            .map(|a| a.iter().map(|e| PlanEdge { from: text(e, "from"), to: text(e, "to"), kind: text(e, "kind") }).collect())
            .unwrap_or_default();
        let gates = doc["graph"]["gates"]
            .as_array()
            .map(|a| {
                a.iter()
                    .map(|g| PlanGate {
                        id: text(g, "id"),
                        label: text(g, "label"),
                        after: text(g, "after"),
                        who: text(g, "who"),
                        needs: text(g, "needs"),
                        resets_on: text(g, "resets_on"),
                        by: g["by"].as_array().map(|a| a.iter().filter_map(|v| v.as_str().map(String::from)).collect()).unwrap_or_default(),
                    })
                    .collect()
            })
            .unwrap_or_default();
        let workers: Vec<PlanWorker> = serde_json::from_value(doc["staffing"].clone()).unwrap_or_default();
        Plan {
            schema_version: PLAN_SCHEMA_VERSION.to_string(),
            id: if rec.template == "custom" { String::new() } else { rec.template.clone() },
            version: rec.template_version,
            type_label: text(doc, "type"),
            name: name.to_string(),
            description: String::new(),
            preview: false,
            stages,
            edges,
            gates,
            workers,
        }
    }

    /// This plan with a patch applied: `name`, and whole replacements of `stages`, `edges`, `gates` and `workers`,
    /// and `limits` (a stage id to its `seat`, `wip`, `age_limit_s` and `enforce`, a null clearing one). A key
    /// it does not know is refused. The result is not checked here: [`validate`] does that.
    pub fn patched(&self, patch: &Value) -> Result<Plan, Vec<String>> {
        let Some(obj) = patch.as_object() else {
            return Err(vec!["the patch is an object with the parts to change".to_string()]);
        };
        let mut why = Vec::new();
        for key in obj.keys() {
            if !PATCH_KEYS.contains(&key.as_str()) {
                why.push(format!("\"{key}\" is not something a patch changes (it changes {})", PATCH_KEYS.join(", ")));
            }
        }
        if obj.is_empty() {
            why.push("the patch changes nothing".to_string());
        }
        if !why.is_empty() {
            return Err(why);
        }
        let mut next = self.clone();
        fn read<T: serde::de::DeserializeOwned>(obj: &serde_json::Map<String, Value>, key: &str, why: &mut Vec<String>) -> Option<T> {
            let v = obj.get(key)?;
            match serde_json::from_value::<T>(v.clone()) {
                Ok(t) => Some(t),
                Err(e) => {
                    why.push(format!("{key}: {e}"));
                    None
                }
            }
        }
        if let Some(name) = read::<String>(obj, "name", &mut why) {
            next.name = name;
        }
        if let Some(v) = read::<Vec<PlanStage>>(obj, "stages", &mut why) {
            next.stages = v;
        }
        if let Some(v) = read::<Vec<PlanEdge>>(obj, "edges", &mut why) {
            next.edges = v;
        }
        if let Some(v) = read::<Vec<PlanGate>>(obj, "gates", &mut why) {
            next.gates = v;
        }
        if let Some(v) = read::<Vec<PlanWorker>>(obj, "workers", &mut why) {
            next.workers = v;
        }
        if let Some(limits) = obj.get("limits") {
            match limits.as_object() {
                None => why.push("limits: an object from a stage id to its limits".to_string()),
                Some(map) => {
                    for (id, l) in map {
                        let Some(stage) = next.stages.iter_mut().find(|s| s.id == *id) else {
                            why.push(format!("limits: there is no stage \"{id}\""));
                            continue;
                        };
                        let Some(l) = l.as_object() else {
                            why.push(format!("limits: \"{id}\" is an object"));
                            continue;
                        };
                        for (k, v) in l {
                            if let Err(reason) = set_limit(stage, k, v) {
                                why.push(format!("limits: \"{id}\": {reason}"));
                            }
                        }
                    }
                }
            }
        }
        if why.is_empty() { Ok(next) } else { Err(why) }
    }
}

/// Set one limit of a stage from a patch value. A null clears it; a value of the wrong type is refused, never
/// turned into a clear.
fn set_limit(stage: &mut PlanStage, key: &str, v: &Value) -> Result<(), String> {
    let wrong = |want: &str| format!("{key} is {want}, or null to clear it");
    match key {
        "seat" => stage.seat = if v.is_null() { None } else { Some(v.as_str().ok_or_else(|| wrong("a seat name"))?.to_string()) },
        "wip" => stage.wip = if v.is_null() { None } else { Some(v.as_i64().ok_or_else(|| wrong("a whole number"))?) },
        "age_limit_s" => stage.age_limit_s = if v.is_null() { None } else { Some(v.as_i64().ok_or_else(|| wrong("a whole number of seconds"))?) },
        "enforce" => stage.enforce = if v.is_null() { false } else { v.as_bool().ok_or_else(|| wrong("true or false"))? },
        other => return Err(format!("\"{other}\" is not seat, wip, age_limit_s or enforce")),
    }
    Ok(())
}

/// Every rule of §3.1, each broken one as a sentence for the person or agent who sent the plan. Empty means
/// the plan is good. Nothing is repaired.
pub fn validate(plan: &Plan) -> Vec<String> {
    let mut why = Vec::new();
    if plan.schema_version != PLAN_SCHEMA_VERSION {
        why.push(format!("schemaVersion is \"{}\"; this AgentMux reads \"{PLAN_SCHEMA_VERSION}\"", plan.schema_version));
    }
    let name = plan.name.trim();
    if name.is_empty() {
        why.push("the plan needs a name".to_string());
    } else if name.chars().count() > MAX_NAME {
        why.push(format!("the name is at most {MAX_NAME} characters"));
    }
    // Stages: exactly the Kanban's own rules.
    why.extend(stages::validate(&plan.stage_set()));
    let seats = check_workers(plan, &mut why);
    check_stage_limits(plan, &seats, &mut why);
    check_edges(plan, &mut why);
    check_gates(plan, &mut why);
    why
}

/// The plan's workers (seats): how many, how each is named, none twice. Returns the seat names.
fn check_workers<'a>(plan: &'a Plan, why: &mut Vec<String>) -> HashSet<&'a str> {
    if plan.workers.len() > MAX_WORKERS {
        why.push(format!("a plan staffs at most {MAX_WORKERS} seats"));
    }
    let mut seats: HashSet<&str> = HashSet::new();
    for (i, w) in plan.workers.iter().enumerate() {
        let at = |what: String| format!("worker {}: {what}", i + 1);
        if !word_ok(&w.seat) {
            why.push(at(format!("its seat \"{}\" is lower case letters, digits and hyphens, up to {MAX_ID}", w.seat)));
        } else if !seats.insert(w.seat.as_str()) {
            why.push(at(format!("its seat \"{}\" is used by another worker", w.seat)));
        }
        if w.harness.chars().count() > 40 || w.suggested_model.chars().count() > 80 {
            why.push(at("its harness is at most 40 characters and its suggested model at most 80".to_string()));
        }
    }
    seats
}

/// Each stage's seat (one of the workers) and limits.
fn check_stage_limits(plan: &Plan, seats: &HashSet<&str>, why: &mut Vec<String>) {
    for (i, s) in plan.stages.iter().enumerate() {
        let at = |what: String| format!("stage {}: {what}", i + 1);
        if let Some(seat) = s.seat.as_deref() {
            if !seats.contains(seat) {
                why.push(at(format!("its seat \"{seat}\" is not one of the plan's workers")));
            }
        }
        if s.wip.is_some_and(|w| w < 1) {
            why.push(at("its work-in-progress limit is at least 1".to_string()));
        }
        if s.age_limit_s.is_some_and(|a| a < 60) {
            why.push(at("its age limit is at least 60 seconds".to_string()));
        }
    }
}

/// Each edge joins two sources and has a known kind.
fn check_edges(plan: &Plan, why: &mut Vec<String>) {
    for (i, e) in plan.edges.iter().enumerate() {
        let at = |what: String| format!("edge {}: {what}", i + 1);
        for end in [&e.from, &e.to] {
            if !SOURCES.contains(&end.as_str()) {
                why.push(at(format!("\"{end}\" is not a source (the sources are {})", SOURCES.join(", "))));
            }
        }
        if !EDGE_KINDS.contains(&e.kind.as_str()) {
            why.push(at(format!("its kind \"{}\" is not one of {}", e.kind, EDGE_KINDS.join(", "))));
        }
    }
}

/// How a gate's `by` names a drone that may mark it: the drone at one graph version.
pub fn drone_name(id: &str, graph_hash: &str) -> String {
    format!("drone:{id}@{graph_hash}")
}

/// Whether `name` can stand in a gate's `by`.
fn by_ok(name: &str) -> bool {
    if name.chars().any(char::is_control) {
        return false;
    }
    let Some(drone) = name.strip_prefix("drone:") else { return name.chars().count() <= 80 };
    drone.split_once('@').is_some_and(|(id, hash)| {
        (1..=80).contains(&id.len()) && hash.len() == 64 && hash.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
    })
}

/// The gates: how many, a unique id and label, a source to come after, and a consistent who, needs and resets_on.
fn check_gates(plan: &Plan, why: &mut Vec<String>) {
    if plan.gates.len() > MAX_GATES {
        why.push(format!("a plan has at most {MAX_GATES} gates"));
    }
    let mut ids: HashSet<String> = HashSet::new();
    for (i, raw) in plan.gates.iter().enumerate() {
        let g = Plan::gate_filled(raw);
        let at = |what: String| format!("gate {}: {what}", i + 1);
        if !word_ok(&g.id) {
            why.push(at(format!("its id \"{}\" is lower case letters, digits and hyphens, up to {MAX_ID}", g.id)));
        } else if !ids.insert(g.id.clone()) {
            why.push(at(format!("its id \"{}\" is used by another gate", g.id)));
        }
        if g.label.chars().count() > 40 || g.label.chars().any(char::is_control) {
            why.push(at("its label is at most 40 characters, with no control character".to_string()));
        }
        if !SOURCES.contains(&g.after.as_str()) {
            why.push(at(format!("\"{}\" is not a source to come after (the sources are {})", g.after, SOURCES.join(", "))));
        }
        for (value, allowed, field) in [(&g.who, &WHO[..], "who"), (&g.needs, &NEEDS[..], "needs"), (&g.resets_on, &RESETS_ON[..], "resets_on")] {
            if !allowed.contains(&value.as_str()) {
                why.push(at(format!("{field} \"{value}\" is not one of {}", allowed.join(", "))));
            }
        }
        if g.needs == "computed" && !COMPUTED_GATES.contains(&g.id.as_str()) {
            why.push(at(format!("\"{}\" is not a gate the Kanban computes (those are {}); use needs \"marks\"", g.id, COMPUTED_GATES.join(", "))));
        }
        if g.needs == "computed" && g.who != "computed" {
            why.push(at("a gate the Kanban computes has who \"computed\"".to_string()));
        }
        if g.needs == "marks" && g.who == "computed" {
            why.push(at("a gate that waits on a mark is attested by an \"agent\" or a \"person\"".to_string()));
        }
        if g.resets_on == "new_evidence" && g.needs != "marks" {
            why.push(at("new_evidence is for a gate that waits on a mark (needs \"marks\")".to_string()));
        }
        if let Some(never) = could_never_pass(plan, &g.id, &g.after, &g.resets_on) {
            why.push(at(never));
        }
        if !raw.by.is_empty() && g.who != "agent" {
            why.push(at("by names the agents that may mark it, for a gate an \"agent\" attests".to_string()));
        }
        if g.by.len() != raw.by.len() || g.by.len() > 16 || !g.by.iter().all(|a| by_ok(a)) {
            why.push(at("by is at most 16 names, each an agent (1 to 80 characters, no control character) or a drone as drone:<id>@<graph hash>".to_string()));
        }
    }
}

/// Why a gate could never pass where it stands, if it could not.
fn could_never_pass(plan: &Plan, id: &str, after: &str, resets_on: &str) -> Option<String> {
    if resets_on == "new_evidence" && matches!(after, "backlog" | "research" | "specd") {
        return Some(
            "new_evidence there could never pass: a card's evidence is set once somebody works it, so put the gate after progress or a later stage"
                .to_string(),
        );
    }
    // A stage for research and specd alone takes every card on to the build (`Factory advance`), so no spec is accepted.
    let straight_to_the_build = |s: &&PlanStage| {
        let takes = |source: &str| s.takes.iter().any(|t| t == source);
        takes("research") && takes("specd") && !takes("backlog") && !takes("progress")
    };
    let stage = plan.stages.iter().find(straight_to_the_build).filter(|_| id == "spec-approval")?;
    Some(format!(
        "the stage \"{}\" takes every card through research straight to the build, where no spec is accepted: leave spec-approval out, or give research and specd their own stages",
        stage.id
    ))
}

#[cfg(test)]
#[path = "plan_tests.rs"]
mod tests;
