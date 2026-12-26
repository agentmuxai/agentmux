// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The check of a whole drone graph, for an author who cannot see a canvas
//! (docs/specs/SPEC_DRONE_AGENT_FIRST_2026_12_05.md §3.4).
//!
//! It is the union of four things, in this order, and it never runs a node and never stores anything:
//!
//! 1. each node's parameters against its kind's schema (`drone::kinds`): required fields, types, ranges, a reference
//!    where one may not be, a credential written into a field, a `{{reference}}` that names nothing;
//! 2. the graph's structure (`executor::schedule::analyze`): edges to nowhere, a loop with no guard, for-each bodies,
//!    Join, Wait, Run and timeout limits;
//! 3. the Rule of Two (`rule_of_two::check_tree`), over the drones this one calls too;
//! 4. what the graph can do: its effects, its credentials and the most a loop lets an effect run.
//!
//! Every problem names the node and the field, carries a stable code, says why and, where there is one, the fix. The
//! check returns all of them at once, so an author fixes a draft in one pass, not one error at a time.

use std::collections::{BTreeMap, BTreeSet, HashSet};

use serde_json::{json, Value};

use crate::agents::tool_limit;
use crate::drone::executor::schedule::{self, Issue, Plan};
use crate::drone::kinds::{self, Kind, Param, Ty};
use crate::drone::payload_schema::PayloadField;
use crate::drone::rule_of_two::{self, LoadDrone};
use crate::drone::types::{BlockKind, DroneGraph, FlowNode};

/// What a `{{reference}}` may start with besides a node's id.
const REFERENCE_ROOTS: &[&str] = &["trigger", "var", "vars", "env", "item", "index", "this", "param"];

/// Fields a node may carry that no kind lists: the engine reads these on every kind, or the canvas keeps them.
const COMMON_FIELDS: &[&str] = &["kind", "timeout_seconds", "retry", "label", "forge_agent_id"];

/// Header names that carry a credential: their value comes from the Vault (`auth`), never from the graph.
const CREDENTIAL_HEADERS: &[&str] = &["authorization", "proxy-authorization", "x-api-key", "api-key", "cookie", "set-cookie"];

/// One problem, or one thing worth knowing.
#[derive(Debug, Clone, PartialEq)]
pub struct Problem {
    pub node: Option<String>,
    pub field: Option<String>,
    pub code: &'static str,
    pub message: String,
    pub fix: Option<String>,
}

impl Problem {
    fn new(node: &str, field: Option<&str>, code: &'static str, message: impl Into<String>, fix: Option<String>) -> Self {
        Self { node: (!node.is_empty()).then(|| node.to_string()), field: field.map(str::to_string), code, message: message.into(), fix }
    }

    fn json(&self) -> Value {
        let mut v = json!({ "code": self.code, "message": self.message });
        if let Some(n) = &self.node {
            v["node"] = json!(n);
        }
        if let Some(f) = &self.field {
            v["field"] = json!(f);
        }
        if let Some(f) = &self.fix {
            v["fix"] = json!(f);
        }
        v
    }
}

/// What the check found.
#[derive(Debug, Clone, Default)]
pub struct Report {
    /// What stops a save.
    pub errors: Vec<Problem>,
    /// What does not.
    pub warnings: Vec<Problem>,
    /// What each effectful node does, as `{node, effect, what}`.
    pub effects: Vec<Value>,
    /// How many places read a credential from the Vault.
    pub credentials: usize,
    /// The Rule of Two's refusals, as `{code, node, message}`: they stop a save.
    pub findings: Vec<Value>,
    /// The most a loop lets a node run; `null` when the graph's structure is wrong.
    pub bounds: Value,
}

impl Report {
    /// Whether the graph may be stored.
    pub fn ok(&self) -> bool {
        self.errors.is_empty() && self.findings.is_empty()
    }

    pub fn to_json(&self) -> Value {
        json!({
            "ok": self.ok(),
            "errors": self.errors.iter().map(Problem::json).collect::<Vec<_>>(),
            "warnings": self.warnings.iter().map(Problem::json).collect::<Vec<_>>(),
            "effects": self.effects,
            "credentials": self.credentials,
            "findings": self.findings,
            "bounds": self.bounds,
        })
    }
}

fn kind_name(node: &FlowNode) -> &str {
    node.data.get("kind").and_then(Value::as_str).unwrap_or("")
}

/// Check `graph`. `fields` are what the trigger carries (for the Rule of Two), `load` finds a drone it calls, and
/// `own_id` is the drone being checked, when it is stored (a drone may not call itself).
pub fn check(graph: &DroneGraph, fields: &[PayloadField], load: LoadDrone, own_id: Option<&str>) -> Report {
    let mut report = Report::default();
    let ids: HashSet<&str> = graph.nodes.iter().map(|n| n.id.as_str()).collect();
    envelope(graph, &ids, &mut report);

    // The structure first: what it says about a field is not said again by the parameter check.
    let (plan, issues) = match schedule::analyze(graph) {
        Ok(plan) => (Some(plan), Vec::new()),
        Err(issues) => (None, issues),
    };
    let covered = |node: &str, field: &str| issues.iter().any(|i| i.node.as_deref() == Some(node) && names_field(&i.message, field));

    let variables = declared_variables(graph);
    for node in &graph.nodes {
        node_params(node, &ids, &variables, own_id, load, &covered, &mut report);
    }
    // An edge to nowhere is reported by the envelope check, which names the edge's end.
    for issue in issues.iter().filter(|i| !i.message.starts_with("edge references unknown node")) {
        report.errors.push(structure_problem(issue));
    }

    let findings = rule_of_two::check_tree(graph, fields, load);
    report.findings = findings.iter().map(|f| json!({ "code": "rule_of_two", "node": f.node, "message": f.why })).collect();

    report.credentials = crate::backend::job_templates::graph::credentials(graph, None).len();
    report.effects = effects(graph);
    report.bounds = bounds(graph, plan.as_ref(), &report.effects);
    report
}

/// Whether a structure message is about `field`: it names it in backticks, or opens a clause with it. A bare
/// substring would match a short name (`n`, `for`) in almost any message about the node, and hide a real problem.
fn names_field(message: &str, field: &str) -> bool {
    message.contains(&format!("`{field}`")) || message.contains(&format!(" {field} must")) || message.contains(&format!(": {field} must"))
}

/// The graph as a whole: it has nodes, each with its own id, and every edge joins two of them.
fn envelope(graph: &DroneGraph, ids: &HashSet<&str>, report: &mut Report) {
    if graph.nodes.is_empty() {
        report.errors.push(Problem::new("", None, "no_nodes", "the graph has no nodes", Some("add at least a Response node: schema with kind response shows one".to_string())));
    }
    let mut seen = HashSet::new();
    for node in &graph.nodes {
        if node.id.trim().is_empty() {
            report.errors.push(Problem::new("", Some("id"), "bad_node_id", "a node has an empty id", Some("give every node a short unique id such as fetch or notify".to_string())));
        } else if !seen.insert(node.id.as_str()) {
            report.errors.push(Problem::new(&node.id, Some("id"), "bad_node_id", format!("the id {:?} is used by more than one node", node.id), Some("rename one of them".to_string())));
        }
    }
    for edge in &graph.edges {
        for (end, field) in [(&edge.source, "source"), (&edge.target, "target")] {
            if !ids.contains(end.as_str()) {
                report.errors.push(Problem::new(
                    "",
                    Some(field),
                    "dangling_edge",
                    format!("the edge {:?} names the node {end:?}, which is not in the graph", edge.id),
                    Some("point it at a node's id, or remove the edge".to_string()),
                ));
            }
        }
    }
    let responses = graph.nodes.iter().filter(|n| kind_name(n) == "response").count();
    if !graph.nodes.is_empty() && responses != 1 {
        report.warnings.push(Problem::new(
            "",
            None,
            "response_count",
            format!("the graph has {responses} Response nodes; a drone has exactly one, which says what a run produced"),
            Some(if responses == 0 { "add a Response node at the end" } else { "keep one Response node" }.to_string()),
        ));
    }
}

/// The names the graph's Variables nodes declare.
fn declared_variables(graph: &DroneGraph) -> BTreeSet<String> {
    graph
        .nodes
        .iter()
        .filter(|n| kind_name(n) == "variables")
        .filter_map(|n| n.data.get("entries").and_then(Value::as_array))
        .flatten()
        .filter_map(|e| e.get("name").and_then(Value::as_str))
        .map(str::to_string)
        .collect()
}

/// One node's own settings against its kind.
fn node_params(
    node: &FlowNode,
    ids: &HashSet<&str>,
    variables: &BTreeSet<String>,
    own_id: Option<&str>,
    load: LoadDrone,
    covered: &dyn Fn(&str, &str) -> bool,
    report: &mut Report,
) {
    let id = node.id.as_str();
    let Some(data) = node.data.as_object() else {
        report.errors.push(Problem::new(id, Some("data"), "bad_type", "a node's data is an object with a `kind`", Some("write data as { \"kind\": \"agent\", ... }".to_string())));
        return;
    };
    let name = kind_name(node);
    let Some(kind) = kinds::named(name) else {
        let fix = match kinds::nearest(name, kinds::KINDS.iter().map(|k| k.name)) {
            Some(near) => format!("did you mean {near:?}?"),
            None => format!("the kinds are {}; schema lists them", kinds::KINDS.iter().map(|k| k.name).collect::<Vec<_>>().join(", ")),
        };
        let shown = if name.is_empty() { "no kind".to_string() } else { format!("the kind {name:?}") };
        report.errors.push(Problem::new(id, Some("kind"), "unknown_kind", format!("the node has {shown}, which this AgentMux does not have"), Some(fix)));
        return;
    };

    let needed = |param: &Param| param.required || conditionally_required(kind, data, param.name);
    for param in kind.params {
        let value = data.get(param.name).filter(|v| !v.is_null());
        match value {
            None if needed(param) => report.errors.push(missing(id, kind, param)),
            None => {}
            Some(v) => {
                if let Some(problem) = value_problem(id, kind, param, v) {
                    if !covered(id, param.name) {
                        report.errors.push(problem);
                    }
                } else if needed(param) && is_blank(param, v) {
                    report.errors.push(missing(id, kind, param));
                }
                if param.fixed && has_reference(v) {
                    report.errors.push(Problem::new(
                        id,
                        Some(param.name),
                        "reference_not_allowed",
                        format!("`{}` is written in the graph: a {{{{reference}}}} may not choose it, because a value from outside must not decide this", param.name),
                        Some(format!("write the {} itself", param.title.to_lowercase())),
                    ));
                }
            }
        }
    }
    report.errors.extend(presence_needs_a_filter(id, kind, data));
    for key in data.keys() {
        if COMMON_FIELDS.contains(&key.as_str()) || kind.params.iter().any(|p| p.name == key) {
            continue;
        }
        let near = kinds::nearest(key, kind.params.iter().map(|p| p.name));
        report.warnings.push(Problem::new(
            id,
            Some(key),
            "unknown_param",
            format!("a {} node has no field `{key}`; the engine ignores it", kind.name),
            near.map(|n| format!("did you mean `{n}`?")),
        ));
    }
    if kind.kind == BlockKind::Agent {
        report.warnings.extend(compound_commands(id, data));
    }
    secrets(node, report);
    references(node, ids, variables, report);
    if kind.kind == BlockKind::Drone {
        callee(node, own_id, load, report);
    }
}

/// What a kind needs only in one of its modes. A Task node files a task (and needs a `title`), or, with a `note_task`,
/// adds a note to one (and needs the `note`); an App Query of `agent` needs `agent` and one of `memory` needs `entry`. The
/// executor reads only the fields of the mode it is in. (A `presence` query needs one of three, see [`presence_needs_a_filter`].)
fn conditionally_required(kind: &Kind, data: &serde_json::Map<String, Value>, field: &str) -> bool {
    if kind.kind == BlockKind::AppQuery {
        return match data.get("query").and_then(Value::as_str).map(str::trim) {
            Some("agent") => field == "agent",
            Some("memory") => field == "entry",
            _ => false,
        };
    }
    if kind.kind != BlockKind::Task {
        return false;
    }
    let note_mode = match data.get("note_task") {
        None | Some(Value::Null) => false,
        Some(Value::String(s)) => !s.trim().is_empty(),
        Some(_) => true,
    };
    (note_mode && field == "note") || (!note_mode && field == "title")
}

/// An App Query of `presence` asks about a repository, a path or a branch, and the executor refuses it with none of them: the
/// problem to report, or `None`. A value that holds a `{{reference}}` is filled in when the run reaches the node, so it counts.
fn presence_needs_a_filter(id: &str, kind: &Kind, data: &serde_json::Map<String, Value>) -> Option<Problem> {
    if kind.kind != BlockKind::AppQuery || data.get("query").and_then(Value::as_str).map(str::trim) != Some("presence") {
        return None;
    }
    let given = |field: &str| data.get(field).and_then(Value::as_str).is_some_and(|s| !s.trim().is_empty());
    (!(given("repo") || given("path") || given("branch"))).then(|| {
        Problem::new(
            id,
            Some("repo"),
            "missing_param",
            "an app_query node of `presence` needs `repo`, `path` or `branch` (what to look at)",
            Some("set data.repo, data.path or data.branch".to_string()),
        )
    })
}

/// The entries of an Agent node's `allow_commands` that the CLI reads as more than one command: a rule for the whole
/// line does not allow it. A warning, since a line made only of read-only commands runs without one.
fn compound_commands(id: &str, data: &serde_json::Map<String, Value>) -> Vec<Problem> {
    let lines: Vec<&str> = match data.get("allow_commands") {
        Some(Value::String(line)) => vec![line],
        Some(Value::Array(list)) => list.iter().filter_map(Value::as_str).collect(),
        _ => Vec::new(),
    };
    lines
        .into_iter()
        .filter(|line| tool_limit::is_compound(line.trim()))
        .map(|line| {
            Problem::new(
                id,
                Some("allow_commands"),
                "compound_command",
                format!("`allow_commands` entry {line:?} is more than one command to the CLI, which asks about each part, so the agent may be refused it"),
                Some("list each command as its own entry, or put them in a script and list that".to_string()),
            )
        })
        .collect()
}

fn missing(id: &str, kind: &Kind, param: &Param) -> Problem {
    Problem::new(
        id,
        Some(param.name),
        "missing_param",
        format!("a {} node needs `{}` ({})", kind.name, param.name, param.title.to_lowercase()),
        Some(format!("set data.{}, or reference a variable with {{{{var.name}}}}; schema with kind {} says what it takes", param.name, kind.name)),
    )
}

/// Whether the value is text that is empty, or a list with nothing in it, where something is required.
fn is_blank(param: &Param, v: &Value) -> bool {
    match (param.ty, v) {
        (Ty::Text, Value::String(s)) => s.trim().is_empty(),
        (Ty::List, Value::Array(a)) => a.is_empty(),
        _ => false,
    }
}

fn has_reference(v: &Value) -> bool {
    // A template's `{{param.x}}` is filled in before the graph is stored, so it is not outside text.
    let outside = |s: &str| references_in(s).iter().any(|r| !r.starts_with("param.") && r != "param");
    match v {
        Value::String(s) => outside(s),
        Value::Array(a) => a.iter().any(has_reference),
        Value::Object(m) => m.values().any(has_reference),
        _ => false,
    }
}

/// What is wrong with `v` as the value of `param`, or `None`. A text that holds a `{{reference}}` stands for any type.
fn value_problem(id: &str, kind: &Kind, param: &Param, v: &Value) -> Option<Problem> {
    // A text that holds a reference stands for the value it will be, where the executor fills references in. Where it reads the
    // field as written (a number, an object, a list, a choice), a reference from outside is not a value: it is a setting that is
    // lost when the run reaches the node, so it falls through to the type and choice checks and is refused there.
    if v.as_str().is_some_and(|s| s.contains("{{")) && (param.resolves || !has_reference(v)) {
        return None;
    }
    let bad_type = |want: &str| {
        Problem::new(
            id,
            Some(param.name),
            "bad_type",
            format!("`{}` of a {} node is {want}, and it is {}", param.name, kind.name, describe(v)),
            Some(format!("write {} as {want}", param.name)),
        )
    };
    let wrong = match param.ty {
        Ty::Text if !v.is_string() => Some("text"),
        Ty::Number if !v.is_number() => Some("a number"),
        Ty::Int if !(v.as_i64().is_some() || v.as_u64().is_some()) => Some("a whole number"),
        Ty::Object if !v.is_object() => Some("an object"),
        Ty::List if !v.is_array() => Some("a list"),
        _ => None,
    };
    if let Some(want) = wrong {
        return Some(bad_type(want));
    }
    if let (false, Some(s)) = (param.choices.is_empty(), v.as_str()) {
        let spelt = match param.spelling {
            kinds::Spelling::Exact => param.choices.contains(&s),
            kinds::Spelling::Trimmed => param.choices.contains(&s.trim()),
            kinds::Spelling::AnyCase => param.choices.iter().any(|c| c.eq_ignore_ascii_case(s)),
        };
        if !spelt {
            return Some(Problem::new(
                id,
                Some(param.name),
                "bad_value",
                format!("`{}` of a {} node is one of {}, and it is {s:?}", param.name, kind.name, param.choices.join(", ")),
                Some(match kinds::nearest(s, param.choices.iter().copied()) {
                    Some(near) => format!("did you mean {near:?}?"),
                    None => format!("use one of {}", param.choices.join(", ")),
                }),
            ));
        }
    }
    if let (Some(n), true) = (v.as_f64(), param.min.is_some() || param.max.is_some()) {
        let (lo, hi) = (param.min.unwrap_or(f64::MIN), param.max.unwrap_or(f64::MAX));
        if n < lo || n > hi {
            let range = match (param.min, param.max) {
                (Some(a), Some(b)) => format!("from {a} to {b}"),
                (Some(a), None) => format!("{a} or more"),
                _ => format!("at most {}", param.max.unwrap_or_default()),
            };
            return Some(Problem::new(id, Some(param.name), "out_of_range", format!("`{}` of a {} node is {range}, and it is {n}", param.name, kind.name), Some(format!("set it {range}"))));
        }
    }
    None
}

fn describe(v: &Value) -> &'static str {
    match v {
        Value::Null => "empty",
        Value::Bool(_) => "true or false",
        Value::Number(_) => "a number",
        Value::String(_) => "text",
        Value::Array(_) => "a list",
        Value::Object(_) => "an object",
    }
}

/// A credential written into a node: a token's shape anywhere in it, or a literal in a header that carries one. The
/// value is never put in the answer.
fn secrets(node: &FlowNode, report: &mut Report) {
    let Some(data) = node.data.as_object() else { return };
    let mut hits: BTreeSet<String> = BTreeSet::new();
    for (field, v) in data {
        if looks_secret(v) {
            hits.insert(field.clone());
        }
    }
    if let Some(headers) = data.get("headers").and_then(Value::as_object) {
        for (name, v) in headers {
            let literal = v.as_str().is_some_and(|s| !s.trim().is_empty() && !s.contains("{{"));
            if literal && CREDENTIAL_HEADERS.contains(&name.to_ascii_lowercase().as_str()) {
                hits.insert("headers".to_string());
            }
        }
    }
    for field in hits {
        report.errors.push(Problem::new(
            &node.id,
            Some(&field),
            "credential_literal",
            format!("`{field}` holds what looks like a credential; a secret never goes in a graph"),
            Some("put it in the Vault and reference it: an API node's auth is { \"vault\": \"<entry id>\", \"as\": \"bearer\" }".to_string()),
        ));
    }
}

fn looks_secret(v: &Value) -> bool {
    match v {
        Value::String(s) => agentmux_common::redact::redact_token_shapes(s) != *s,
        Value::Array(a) => a.iter().any(looks_secret),
        Value::Object(m) => m.values().any(looks_secret),
        _ => false,
    }
}

/// Every `{{reference}}` in `text`, as the path it names (a filter after `|` is not part of it).
fn references_in(text: &str) -> Vec<String> {
    let mut found = Vec::new();
    let mut rest = text;
    while let Some(open) = rest.find("{{") {
        let Some(len) = rest[open + 2..].find("}}") else { break };
        found.push(rest[open + 2..open + 2 + len].split('|').next().unwrap_or("").trim().to_string());
        rest = &rest[open + 2 + len + 2..];
    }
    found
}

fn each_string<'a>(v: &'a Value, out: &mut Vec<&'a str>) {
    match v {
        Value::String(s) => out.push(s),
        Value::Array(a) => a.iter().for_each(|e| each_string(e, out)),
        Value::Object(m) => m.values().for_each(|e| each_string(e, out)),
        _ => {}
    }
}

/// A `{{reference}}` that names a node or variable the graph does not have. A warning: the engine leaves such a token
/// as it is, so it is not a refusal, but it is almost always a slip.
fn references(node: &FlowNode, ids: &HashSet<&str>, variables: &BTreeSet<String>, report: &mut Report) {
    let Some(data) = node.data.as_object() else { return };
    let mut warned: BTreeSet<(String, String)> = BTreeSet::new();
    for (field, v) in data {
        let mut texts = Vec::new();
        each_string(v, &mut texts);
        for text in texts {
            for r in references_in(text) {
                let mut parts = r.split('.');
                let (root, second) = (parts.next().unwrap_or(""), parts.next());
                let problem = if root == "var" || root == "vars" {
                    second.filter(|n| !n.is_empty() && !variables.contains(*n)).map(|n| (format!("{{{{{r}}}}} reads the variable {n:?}, which no Variables node declares"), "declare it in a Variables node's entries".to_string()))
                } else if !root.is_empty() && !REFERENCE_ROOTS.contains(&root) && !ids.contains(root) {
                    Some((format!("{{{{{r}}}}} names {root:?}, which is not a node of this graph"), "use a node's id, or {{var.name}} or {{trigger.name}}".to_string()))
                } else {
                    None
                };
                if let Some((message, fix)) = problem {
                    if warned.insert((field.clone(), r.clone())) {
                        report.warnings.push(Problem::new(&node.id, Some(field), "unknown_reference", message, Some(fix)));
                    }
                }
            }
        }
    }
}

/// A Drone node: not the drone itself, and one that exists.
fn callee(node: &FlowNode, own_id: Option<&str>, load: LoadDrone, report: &mut Report) {
    let Ok(spec) = crate::drone::executor::blocks::call::parse(node) else { return };
    if own_id == Some(spec.drone.as_str()) {
        report.errors.push(Problem::new(&node.id, Some("drone"), "self_call", "a drone cannot call itself", Some("call a different drone, or loop with a Condition inside this one".to_string())));
    } else if load(&spec.drone, spec.version).is_none() {
        report.warnings.push(Problem::new(
            &node.id,
            Some("drone"),
            "unknown_drone",
            format!("no drone {:?} on this computer{}", spec.drone, spec.version.map(|v| format!(" with a saved version {v}")).unwrap_or_default()),
            Some("use the id Drone list shows".to_string()),
        ));
    }
}

/// A structure issue from `analyze`, as a problem with a code the author can match on.
fn structure_problem(issue: &Issue) -> Problem {
    let m = issue.message.as_str();
    let code = if m.contains("loop with no Condition") {
        "unguarded_loop"
    } else if m.contains("for-each") || m.contains("body") {
        "foreach_body"
    } else if m.contains("only be reached from each other") {
        "unreachable_loop"
    } else if m.contains("timeout_seconds") {
        "bad_timeout"
    } else {
        "graph_structure"
    };
    let fix = match code {
        "unguarded_loop" => Some("put a Condition in the loop: its max_iterations (25 when left out) is what stops it".to_string()),
        "unreachable_loop" => Some("add a node that leads into the loop".to_string()),
        _ => None,
    };
    Problem { node: issue.node.clone(), field: None, code, message: issue.message.clone(), fix }
}

/// What the effectful nodes do. Reads of AgentMux's own state, Variables, Conditions and the like are not listed.
fn effects(graph: &DroneGraph) -> Vec<Value> {
    let mut out = Vec::new();
    for node in &graph.nodes {
        let Some(kind) = kinds::named(kind_name(node)) else { continue };
        let text = |key: &str| node.data.get(key).and_then(Value::as_str).map(str::trim).unwrap_or("").to_string();
        let (effect, what) = match kind.kind {
            BlockKind::Api => {
                let method = match text("method").to_uppercase() {
                    m if m.is_empty() => "GET".to_string(),
                    m => m,
                };
                let call = format!("{method} {}", text("url"));
                if rule_of_two::writes_outside(node, kind.kind) {
                    ("writes_outside", call)
                } else if node.data.get("auth").and_then(|a| a.get("vault")).is_some() {
                    ("reads_with_credential", call)
                } else {
                    ("reads_outside", call)
                }
            }
            BlockKind::Run if crate::drone::executor::blocks::run_host::is_host(node) => {
                ("writes_outside", format!("runs on this computer: {}", node.data.get("command").cloned().unwrap_or(Value::Null)))
            }
            BlockKind::Run => ("writes_outside", format!("runs {}", node.data.get("command").and_then(Value::as_array).and_then(|c| c.first()).and_then(Value::as_str).unwrap_or("a command"))),
            BlockKind::Drone => ("writes_outside", format!("calls the drone {}", text("drone"))),
            BlockKind::Agent if rule_of_two::writes_outside(node, kind.kind) => ("writes_outside", "starts an agent that may run commands".to_string()),
            BlockKind::Agent => ("starts_agent", "starts an agent".to_string()),
            BlockKind::Spawn => ("starts_agent", format!("starts a worker under {}", text("leader"))),
            BlockKind::Message => ("messages_agent", format!("sends a message to {}", text("to"))),
            BlockKind::Task => ("files_task", format!("files a task: {}", text("title"))),
            BlockKind::Notify => ("notifies_person", format!("notifies the person: {}", text("title"))),
            _ => continue,
        };
        out.push(json!({ "node": node.id, "effect": effect, "what": what }));
    }
    out
}

/// The most a loop lets each effectful node run, and the largest loop limit in the graph.
fn bounds(graph: &DroneGraph, plan: Option<&Plan>, effects: &[Value]) -> Value {
    let Some(plan) = plan else { return Value::Null };
    let loop_cap = |id: &str| -> u64 {
        let Some(group) = plan.cycle_of.get(id) else { return 1 };
        group.iter().filter_map(|n| plan.guards.get(n)).map(|g| u64::from(g.max_iterations)).max().unwrap_or(1)
    };
    // A for-each's body has no edges of its own, so it is on no cycle: it runs as often as the for-each does, and
    // that is as often as the loop the for-each sits in goes round, times its items.
    let per_item: BTreeMap<&str, (&str, u64)> = graph
        .nodes
        .iter()
        .filter(|n| kind_name(n) == "foreach")
        .filter_map(|n| schedule::foreach_config(n).ok().map(|cfg| (n, cfg)))
        .filter_map(|(owner, cfg)| graph.nodes.iter().find(|b| b.id == cfg.body).map(|b| (b.id.as_str(), (owner.id.as_str(), cfg.max_items as u64))))
        .collect();
    let runs: Vec<Value> = effects
        .iter()
        .filter(|e| matches!(e["effect"].as_str(), Some("writes_outside" | "starts_agent" | "messages_agent" | "files_task")))
        .filter_map(|e| {
            let id = e["node"].as_str()?;
            let up_to = match per_item.get(id) {
                Some((owner, items)) => loop_cap(owner).saturating_mul(*items),
                None => loop_cap(id),
            };
            (up_to > 1).then(|| json!({ "node": id, "up_to": up_to }))
        })
        .collect();
    let max_iterations = plan.guards.values().map(|g| g.max_iterations).max();
    json!({ "max_iterations": max_iterations, "max_runs_of_effects": runs })
}

#[cfg(test)]
#[path = "check_tests.rs"]
mod tests;
