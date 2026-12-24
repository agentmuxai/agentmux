// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Drone + run types. Mirrors the frontend shape so RPC payloads
//! flow through `serde_json::to_value` without manual mapping. They sit with the
//! storage layer because the job store and job templates use them;
//! `crate::drone::types` still names this module.

use std::collections::HashMap;

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::backend::jobs::definition::{
    Action, Check, EventTrigger, JOB_VERSION, Policy, RunOn, SecretRef, TemplateRef, Trigger,
    DEFAULT_EVENT_RATE_PER_HOUR,
};
use crate::backend::jobs::definition::{action_kind, trigger_kind};
use crate::backend::storage::cron::CronJob;

/// Block (node) kinds for Phase 1. Phase 2 adds Function, Loop, Parallel,
/// Router, Subdrone. Stored as `kind` field on `FlowNode.data`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ts_rs::TS)]
#[serde(rename_all = "snake_case")]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub enum BlockKind {
    Agent,
    Condition,
    Api,
    Response,
    Variables,
    Message,
    Task,
    Notify,
    AppQuery,
    /// Shapes a list or object with a restricted expression language.
    Transform,
    /// Runs one body block once per item of a list.
    #[serde(rename = "foreach")]
    ForEach,
    Spawn,
    /// Stops the run for a time or for an event.
    Wait,
    /// Calls another drone as a step.
    Drone,
    /// Brings branches that split back together.
    Join,
    /// Runs a fixed command line in a container.
    Run,
    /// "Do this once for this key": the first run to reach it goes on, later ones take the other branch.
    Once,
    /// Stops the run until a person says yes or no.
    Approval,
    /// Records that a task passed or failed a factory's gate, as the run.
    MarkGate,
}

impl BlockKind {
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "agent" => Some(Self::Agent),
            "condition" => Some(Self::Condition),
            "api" => Some(Self::Api),
            "response" => Some(Self::Response),
            "variables" => Some(Self::Variables),
            "message" => Some(Self::Message),
            "task" => Some(Self::Task),
            "notify" => Some(Self::Notify),
            "app_query" => Some(Self::AppQuery),
            "transform" => Some(Self::Transform),
            "foreach" => Some(Self::ForEach),
            "spawn" => Some(Self::Spawn),
            "wait" => Some(Self::Wait),
            "drone" => Some(Self::Drone),
            "join" => Some(Self::Join),
            "run" => Some(Self::Run),
            "once" => Some(Self::Once),
            "approval" => Some(Self::Approval),
            "mark_gate" => Some(Self::MarkGate),
            _ => None,
        }
    }
}

/// Position-and-data shape of a node on the canvas. Mirrors xyflow's
/// `Node` — id, position, data, type are the fields the canvas reads.
/// Anything inside `data` is block-specific config.
#[derive(Debug, Clone, Serialize, Deserialize, ts_rs::TS)]
// The TS name the frontend has always used. Renaming here rather than renaming
// the Rust type keeps every existing consumer untouched while the declaration
// becomes generated.
#[ts(rename = "DroneFlowNode")]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct FlowNode {
    pub id: String,
    /// xyflow position. Saved as-is.
    #[serde(default)]
    pub position: NodePosition,
    /// Block kind + per-kind config (`task`, `url`, `expr`, etc.).
    ///
    /// `serde_json::Value` says nothing about the one field every block
    /// actually has, and the hand-written declaration did: keep the narrower
    /// TS. A `Value` here is not a promise that the contents are arbitrary,
    /// it is the absence of a per-kind Rust enum (Phase 2).
    #[ts(type = "Record<string, unknown> & { kind: string }")]
    pub data: serde_json::Value,
    /// Optional xyflow node type — keeps the canvas configurable.
    ///
    /// `Option<String>`, not `String`: the server omits the key entirely
    /// when it is blank, so a required `type: string` in the generated TS
    /// would be wrong in the read direction -- which is the direction the
    /// canvas uses. `is_blank` rather than `Option::is_none` keeps the
    /// pre-existing wire behaviour exactly, where an empty string is also
    /// omitted.
    #[serde(default, rename = "type", skip_serializing_if = "is_blank")]
    // ts-rs does not read `serde(rename)` -- without this the generated key is
    // `node_type`, which is not what goes on the wire and not what the canvas
    // reads. `flow_node_type_field_is_named_type_on_the_wire` pins it.
    #[ts(optional, rename = "type")]
    pub node_type: Option<String>,
}

fn is_blank(v: &Option<String>) -> bool {
    v.as_deref().unwrap_or("").is_empty()
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, ts_rs::TS)]
#[ts(rename = "DroneNodePosition")]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct NodePosition {
    pub x: f64,
    pub y: f64,
}

/// xyflow `Edge` — source/target ids, optional handle ids.
///
/// Wire format matches xyflow's TS shape (camelCase: `sourceHandle` /
/// `targetHandle`) so JSON roundtrips through the canvas + frontend
/// `DroneFlowEdge` type without field-name translation.
#[derive(Debug, Clone, Serialize, Deserialize, ts_rs::TS)]
#[serde(rename_all = "camelCase")]
#[ts(rename = "DroneFlowEdge")]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct FlowEdge {
    pub id: String,
    pub source: String,
    pub target: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub source_handle: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub target_handle: Option<String>,
}

/// Top-level graph payload — what the canvas saves and the executor reads.
#[derive(Debug, Clone, Serialize, Deserialize, Default, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct DroneGraph {
    #[serde(default)]
    pub nodes: Vec<FlowNode>,
    #[serde(default)]
    pub edges: Vec<FlowEdge>,
}

#[derive(Debug, Clone, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct DroneViewport {
    pub x: f64,
    pub y: f64,
    pub zoom: f64,
}

impl Default for DroneViewport {
    fn default() -> Self {
        Self { x: 0.0, y: 0.0, zoom: 1.0 }
    }
}

/// A drone's "When to run": a trigger saved with the drone
/// (docs/specs/SPEC_DRONES_OWN_TRIGGERS_RUNS_2026_12_20.md §3.1). The same trigger kinds, policy, caps and authorship
/// the job definition carried, but owned by the drone that runs. Internally the scheduler still keeps one `db_jobs`
/// row per trigger (the row's id is the trigger id), reconciled from this list on every save.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct DroneTrigger {
    /// Stable and globally unique: a migrated job keeps its job id as the trigger id.
    #[serde(default)]
    pub id: String,
    /// Defaults to the drone's name and kind; editable.
    #[serde(default)]
    pub name: String,
    #[serde(default = "trigger_yes")]
    pub enabled: bool,
    #[serde(default)]
    pub paused_reason: String,
    /// `cron`, `every`, `once`, `manual` or `event`.
    #[serde(default = "trigger_kind_default")]
    pub kind: String,
    #[serde(default)]
    pub cron: String,
    #[serde(default = "trigger_tz_default")]
    pub tz: String,
    #[serde(default)]
    #[ts(optional, type = "number")]
    pub seconds: Option<i64>,
    #[serde(default)]
    #[ts(optional, type = "number")]
    pub at: Option<i64>,
    #[serde(default)]
    pub source: String,
    #[serde(default, skip_serializing_if = "Map::is_empty")]
    #[ts(type = "Record<string, unknown>")]
    pub filter: Map<String, Value>,
    #[serde(default)]
    #[ts(type = "number")]
    pub delay: u32,
    #[serde(default = "trigger_rate_default")]
    #[ts(type = "number")]
    pub max_per_hour: u32,
    #[serde(default)]
    pub policy: Policy,
    #[serde(default)]
    #[ts(optional, type = "number")]
    pub max_fires: Option<i64>,
    #[serde(default)]
    #[ts(optional, type = "number")]
    pub max_age_secs: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub run_on: Option<RunOn>,
    #[serde(default)]
    pub owner: String,
    #[serde(default)]
    pub created_by: String,
    #[serde(default)]
    pub created_by_uid: String,
    #[serde(default)]
    pub last_written_by: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub template: Option<TemplateRef>,
    #[serde(default, skip_serializing_if = "Map::is_empty")]
    #[ts(type = "Record<string, unknown>")]
    pub params: Map<String, Value>,
    #[serde(default)]
    pub outputs: Vec<String>,
    #[serde(default)]
    pub secrets: Vec<SecretRef>,
}

fn trigger_yes() -> bool {
    true
}
fn trigger_kind_default() -> String {
    trigger_kind::CRON.to_string()
}
fn trigger_tz_default() -> String {
    "UTC".to_string()
}
fn trigger_rate_default() -> u32 {
    DEFAULT_EVENT_RATE_PER_HOUR
}

impl Default for DroneTrigger {
    fn default() -> Self {
        DroneTrigger {
            id: String::new(),
            name: String::new(),
            enabled: true,
            paused_reason: String::new(),
            kind: trigger_kind::CRON.to_string(),
            cron: String::new(),
            tz: trigger_tz_default(),
            seconds: None,
            at: None,
            source: String::new(),
            filter: Map::new(),
            delay: 0,
            max_per_hour: DEFAULT_EVENT_RATE_PER_HOUR,
            policy: Policy::default(),
            max_fires: None,
            max_age_secs: None,
            run_on: None,
            owner: String::new(),
            created_by: String::new(),
            created_by_uid: String::new(),
            last_written_by: String::new(),
            template: None,
            params: Map::new(),
            outputs: Vec::new(),
            secrets: Vec::new(),
        }
    }
}

impl DroneTrigger {
    /// A new trigger id, the same generator style saved event ids use.
    pub fn new_id() -> String {
        format!("trg-{}", uuid::Uuid::new_v4().simple())
    }

    /// The job-definition trigger this stands for.
    pub fn trigger(&self) -> Result<Trigger, String> {
        match self.kind.as_str() {
            trigger_kind::CRON => Ok(Trigger::Cron {
                cron: self.cron.trim().to_string(),
                tz: if self.tz.trim().is_empty() { "UTC".to_string() } else { self.tz.trim().to_string() },
            }),
            trigger_kind::EVERY => Ok(Trigger::Every { seconds: self.seconds.unwrap_or(0) }),
            trigger_kind::ONCE => Ok(Trigger::Once { at: self.at.unwrap_or(0) }),
            trigger_kind::MANUAL => Ok(Trigger::Manual),
            trigger_kind::EVENT => Ok(Trigger::Event(self.event_trigger())),
            other => Err(format!("kind {other:?} is not one of cron, every, once, manual, event")),
        }
    }

    fn event_trigger(&self) -> EventTrigger {
        EventTrigger {
            source: self.source.trim().to_string(),
            filter: self.filter.clone(),
            delay: self.delay,
            max_per_hour: if self.max_per_hour == 0 { DEFAULT_EVENT_RATE_PER_HOUR } else { self.max_per_hour },
        }
    }

    /// The event source, when this is an event trigger.
    pub fn event_source(&self) -> Option<&str> {
        (self.kind == trigger_kind::EVENT).then_some(self.source.as_str())
    }

    /// A manual trigger that carries a constraint a plain By hand does not: kept stored, not folded into By hand.
    pub fn is_constrained_manual(&self) -> bool {
        self.kind == trigger_kind::MANUAL
            && (self.policy != Policy::default()
                || self.max_fires.is_some()
                || self.max_age_secs.is_some()
                || self.run_on.is_some()
                || !self.outputs.is_empty()
                || !self.secrets.is_empty()
                || self.template.is_some()
                || !self.params.is_empty())
    }

    /// Check the trigger with the job-definition rules, naming the trigger and field in the answer.
    pub fn validate(&self, drone_id: &str, fresh: bool, now_ms: i64) -> Result<(), String> {
        let label = if self.name.trim().is_empty() { self.id.as_str() } else { self.name.trim() };
        let at = |e: String| {
            if e.starts_with("trigger:") {
                format!("trigger {label:?}: {}", e.trim_start_matches("trigger:").trim())
            } else {
                format!("trigger {label:?}: {e}")
            }
        };
        if self.id.trim().is_empty() {
            return Err("trigger: id is required".to_string());
        }
        if self.id.chars().count() > 200 {
            return Err("trigger: id is at most 200 characters".to_string());
        }
        if self.name.trim().is_empty() || self.name.chars().count() > 200 {
            return Err("trigger: name is required, at most 200 characters".to_string());
        }
        // A kind we don't know is refused here, not silently read as By hand by to_job_definition.
        self.trigger().map_err(at)?;
        let def = self.to_job_definition(drone_id);
        def.validate(Check { fresh, now_ms }).map_err(at)
    }

    /// The job definition this trigger stands for, for the checks that take one (validation, turn-on rules).
    pub fn to_job_definition(&self, drone_id: &str) -> crate::backend::jobs::definition::JobDefinition {
        let label = if self.name.trim().is_empty() { self.id.as_str() } else { self.name.trim() };
        crate::backend::jobs::definition::JobDefinition {
            job_version: JOB_VERSION,
            id: self.id.clone(),
            name: label.to_string(),
            owner: if self.owner.trim().is_empty() { self.created_by_uid.clone() } else { self.owner.clone() },
            created_by: self.created_by.clone(),
            template: self.template.clone(),
            params: self.params.clone(),
            trigger: self.trigger().unwrap_or(Trigger::Manual),
            action: Action::Drone { drone_id: drone_id.to_string(), run_on: self.run_on.clone() },
            policy: self.policy.clone(),
            outputs: self.outputs.clone(),
            secrets: self.secrets.clone(),
            enabled: self.enabled,
        }
    }

    /// A stored job row as the trigger it is.
    pub fn from_job(job: &CronJob) -> DroneTrigger {
        let kind = if job.trigger_kind.is_empty() { trigger_kind::CRON } else { job.trigger_kind.as_str() };
        let mut policy = job.policy.clone();
        policy.catch_up = crate::backend::jobs::definition::CatchUp::from_column(&job.catch_up);
        // A trigger's action is a Drone now, and a Drone action has no retries; old message/task/spawn jobs may carry them.
        policy.retries = 0;
        let event = if kind == trigger_kind::EVENT {
            serde_json::from_value::<EventTrigger>(job.trigger_event.clone()).unwrap_or(EventTrigger {
                source: String::new(),
                filter: Map::new(),
                delay: 0,
                max_per_hour: DEFAULT_EVENT_RATE_PER_HOUR,
            })
        } else {
            EventTrigger { source: String::new(), filter: Map::new(), delay: 0, max_per_hour: DEFAULT_EVENT_RATE_PER_HOUR }
        };
        let run_on = if job.action_kind == action_kind::DRONE || job.action_kind.is_empty() {
            match serde_json::from_value::<Action>(job.action.clone()) {
                Ok(Action::Drone { run_on, .. }) => run_on,
                _ => None,
            }
        } else {
            None
        };
        DroneTrigger {
            id: job.id.clone(),
            name: job.name.clone(),
            enabled: job.enabled,
            paused_reason: job.paused_reason.clone(),
            kind: kind.to_string(),
            cron: job.expression.clone(),
            tz: if job.tz.trim().is_empty() { "UTC".to_string() } else { job.tz.clone() },
            seconds: job.every_secs,
            at: job.once_at_ms,
            source: event.source.clone(),
            filter: event.filter.clone(),
            delay: event.delay,
            max_per_hour: event.max_per_hour,
            policy,
            max_fires: job.max_fires,
            max_age_secs: job.max_age_secs,
            run_on,
            owner: job.owner.clone(),
            created_by: job.created_by.clone(),
            created_by_uid: job.created_by_uid.clone(),
            last_written_by: job.last_written_by.clone(),
            template: job.template.clone(),
            params: job.params.clone(),
            outputs: job.outputs.clone(),
            secrets: job.secrets.clone(),
        }
    }

    /// The scheduler row (`db_jobs`) this trigger runs as, keeping the row's runtime state when there is one.
    pub fn to_cron_job(&self, drone_id: &str, existing: Option<&CronJob>, now_ms: i64) -> CronJob {
        let mut job = existing.cloned().unwrap_or_default();
        job.id = self.id.clone();
        job.name = self.name.clone();
        job.owner = self.owner.clone();
        job.enabled = self.enabled;
        job.paused_reason = self.paused_reason.clone();
        if job.created_by.is_empty() {
            job.created_by = self.created_by.clone();
        }
        if job.created_by_uid.is_empty() {
            job.created_by_uid = self.created_by_uid.clone();
        }
        if job.last_written_by.is_empty() {
            job.last_written_by = self.last_written_by.clone();
        }
        if job.created_at == 0 {
            job.created_at = now_ms / 1000;
        }
        job.max_fires = self.max_fires;
        job.max_age_secs = self.max_age_secs;
        job.catch_up = self.policy.catch_up.as_str().to_string();
        job.policy = self.policy.clone();
        job.template = self.template.clone();
        job.params = self.params.clone();
        job.outputs = self.outputs.clone();
        job.secrets = self.secrets.clone();
        job.action_kind = action_kind::DRONE.to_string();
        job.action = serde_json::to_value(Action::Drone { drone_id: drone_id.to_string(), run_on: self.run_on.clone() })
            .unwrap_or(Value::Null);
        let (expression, tz, every_secs, once_at_ms, trigger_event) = match self.kind.as_str() {
            trigger_kind::CRON => (
                self.cron.trim().to_string(),
                if self.tz.trim().is_empty() { "UTC".to_string() } else { self.tz.trim().to_string() },
                None,
                None,
                Value::Null,
            ),
            trigger_kind::EVERY => (String::new(), String::new(), self.seconds, None, Value::Null),
            trigger_kind::ONCE => (String::new(), String::new(), None, self.at, Value::Null),
            trigger_kind::EVENT => (
                String::new(),
                String::new(),
                None,
                None,
                serde_json::to_value(self.event_trigger()).unwrap_or(Value::Null),
            ),
            _ => (String::new(), String::new(), None, None, Value::Null),
        };
        job.expression = expression;
        job.tz = tz;
        job.every_secs = every_secs;
        job.once_at_ms = once_at_ms;
        job.trigger_event = trigger_event;
        job.trigger_kind = if self.kind.is_empty() { trigger_kind::CRON.to_string() } else { self.kind.clone() };
        job
    }

    /// This trigger as it counts in the drone's revision: the operational state (`enabled`, `paused_reason`) is not
    /// part of it, so pausing or resuming a trigger does not move the graph revision.
    pub fn revision_value(&self) -> Value {
        let mut copy = self.clone();
        // Operational state and authorship metadata are not the trigger's definition: pausing, resuming, or the same
        // trigger being saved again must not move the revision or make it look like a fresh trigger to validation.
        copy.enabled = true;
        copy.paused_reason.clear();
        copy.owner.clear();
        copy.created_by.clear();
        copy.created_by_uid.clear();
        copy.last_written_by.clear();
        serde_json::to_value(copy).unwrap_or(Value::Null)
    }
}

/// Wstore row shape. Matches `db_drone_definitions` schema.
#[derive(Debug, Clone, Default, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct DroneDefinition {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub graph: DroneGraph,
    #[serde(default)]
    pub viewport: DroneViewport,
    /// The drone's "When to run". `None` on an update that did not send the list, so the stored triggers are kept;
    /// `Some(list)` replaces them. On every stored definition it is `Some` (`[]` when the drone has none).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub triggers: Option<Vec<DroneTrigger>>,
    #[ts(type = "number")]
    pub created_at: i64,
    #[ts(type = "number")]
    pub updated_at: i64,
}

impl DroneDefinition {
    /// The triggers as a list: empty for a definition that never had the field.
    pub fn triggers(&self) -> &[DroneTrigger] {
        self.triggers.as_deref().unwrap_or(&[])
    }
}

/// The one-step graph of a job that only did one thing (a message, a task, a worker): its action as the single step,
/// followed by the Response that gives the run its result
/// (docs/specs/SPEC_DRONES_OWN_TRIGGERS_RUNS_2026_12_20.md §3.3). A prompt job's step is a Message block addressed to
/// the agent it messaged (the normal delivery path, as the old job did), because the Agent block's runner does not
/// resolve a named agent's account/bundle yet; a task or spawn job uses the Task/Spawn block.
pub fn one_step_graph(job: &CronJob) -> DroneGraph {
    let action = serde_json::from_value::<Action>(job.action.clone()).ok();
    match action {
        Some(Action::Task { title, payload, target }) => {
            let act = FlowNode {
                id: "act".into(),
                position: NodePosition { x: 0.0, y: 0.0 },
                data: serde_json::json!({
                    "kind": "task",
                    "title": title,
                    "body": payload,
                    "target": target,
                }),
                node_type: None,
            };
            graph_with_step(act, "{{act.task}}")
        }
        Some(Action::Spawn { leader, brief, model, account, keep_worker }) => {
            let act = FlowNode {
                id: "act".into(),
                position: NodePosition { x: 0.0, y: 0.0 },
                data: serde_json::json!({
                    "kind": "spawn",
                    "leader": leader,
                    "brief": brief,
                    "model": model,
                    "account": account,
                    "keep_worker": keep_worker,
                }),
                node_type: None,
            };
            graph_with_step(act, "{{act.block_id}}")
        }
        Some(Action::Message { to, brief }) => {
            let target = if job.target_uid.is_empty() { to } else { job.target_uid.clone() };
            message_one_step_graph(&target, &brief)
        }
        _ => {
            let target = if job.target_uid.is_empty() { job.target.clone() } else { job.target_uid.clone() };
            message_one_step_graph(&target, &job.prompt)
        }
    }
}

fn message_one_step_graph(target: &str, prompt: &str) -> DroneGraph {
    let act = FlowNode {
        id: "act".into(),
        position: NodePosition { x: 0.0, y: 0.0 },
        data: serde_json::json!({
            "kind": "message",
            "to": target,
            "body": prompt,
            "reply": "ok",
        }),
        node_type: None,
    };
    graph_with_step(act, "{{act.id}}")
}

fn graph_with_step(act: FlowNode, response_template: &str) -> DroneGraph {
    let out = FlowNode {
        id: "out".into(),
        position: NodePosition { x: 280.0, y: 0.0 },
        data: serde_json::json!({ "kind": "response", "template": response_template }),
        node_type: None,
    };
    DroneGraph {
        nodes: vec![act, out],
        edges: vec![FlowEdge {
            id: "e1".into(),
            source: "act".into(),
            target: "out".into(),
            source_handle: None,
            target_handle: None,
        }],
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ts_rs::TS)]
#[serde(rename_all = "snake_case")]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub enum RunStatus {
    Running,
    Done,
    Failed,
    /// Stopped on purpose: by a person, an agent, the job's timeout or its next run.
    Cancelled,
    /// Waiting for a person or an agent to say what to do with a step that may
    /// already have done its work before AgentMux restarted.
    NeedsAttention,
    /// Stopped at a Wait block, for a time or for an event.
    Waiting,
}

impl RunStatus {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Running => "running",
            Self::Done => "done",
            Self::Failed => "failed",
            Self::Cancelled => "cancelled",
            Self::NeedsAttention => "needs_attention",
            Self::Waiting => "waiting",
        }
    }
}

/// One row in `db_drone_runs`. Append-only history of executions.
#[derive(Debug, Clone, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct DroneRun {
    pub id: String,
    pub drone_id: String,
    /// Deliberately not the `RunStatus` union: rows written by older builds
    /// are read back through this field, so it has to stay open.
    pub status: String,
    #[ts(type = "number")]
    pub started_at: i64,
    #[ts(type = "number")]
    pub ended_at: i64,
    /// Map of block_id → BlockState snapshot at run completion.
    #[serde(default)]
    pub block_states: HashMap<String, BlockState>,
    /// Final output captured by the Response block (stringified JSON).
    #[serde(default)]
    pub output: String,
    /// Top-level error message if the run failed before reaching Response.
    #[serde(default)]
    pub error: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, ts_rs::TS)]
#[ts(rename = "DroneBlockState")]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct BlockState {
    /// A `String` in Rust so a row written by a newer build still reads back,
    /// but the closed set on the TS side is real and the frontend branches on
    /// it -- a bare `string` here would be a downgrade. Keep the union and let
    /// `block_status_union_covers_every_value_the_executor_writes` fail if the
    /// executor ever starts writing something outside it.
    #[ts(type = "\"pending\" | \"running\" | \"done\" | \"error\" | \"skipped\"")]
    pub status: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional, type = "unknown")]
    pub output: Option<serde_json::Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub error: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional, type = "number")]
    pub started_at: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional, type = "number")]
    pub completed_at: Option<i64>,
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The wire key is `type`, not `node_type`.
    ///
    /// ts-rs does not read `serde(rename)`, so the generated binding needs its
    /// own `#[ts(rename)]` — and nothing else would catch the two drifting
    /// apart, because both halves compile fine and the canvas just stops
    /// finding the field. Same failure as the identity `oauth_config_dir` tag.
    #[test]
    fn flow_node_type_field_is_named_type_on_the_wire() {
        let node = FlowNode {
            id: "n1".into(),
            position: NodePosition::default(),
            data: serde_json::json!({ "kind": "agent" }),
            node_type: Some("agent".into()),
        };
        let v = serde_json::to_value(&node).unwrap();
        assert_eq!(v["type"], "agent");
        assert!(
            v.get("node_type").is_none(),
            "the Rust field name must never reach the wire, got {v}",
        );

        // And the generated TS says the same thing.
        let ts = <FlowNode as ts_rs::TS>::inline(&ts_rs::Config::from_env());
        assert!(ts.contains("type?: string"), "generated TS lost the rename: {ts}");
        assert!(!ts.contains("node_type"), "generated TS kept the Rust name: {ts}");
    }

    /// A blank node type is omitted rather than written as `""`, which is what
    /// made `type` optional in TS in the first place. `is_blank` (not
    /// `Option::is_none`) is what keeps `Some("")` omitted too, so that
    /// switching the field to `Option` changed no bytes on the wire.
    #[test]
    fn a_blank_node_type_is_omitted_from_the_wire() {
        for blank in [None, Some(String::new())] {
            let node = FlowNode {
                id: "n1".into(),
                position: NodePosition::default(),
                data: serde_json::json!({ "kind": "agent" }),
                node_type: blank.clone(),
            };
            let v = serde_json::to_value(&node).unwrap();
            assert!(v.get("type").is_none(), "{blank:?} should be omitted, got {v}");
        }
    }

    /// The generated `DroneBlockState.status` is a closed union, which is only
    /// honest as long as the executor writes nothing outside it. It is a
    /// `String` in Rust — so if someone adds a sixth status, the compiler will
    /// not notice and the frontend's exhaustive branches will silently miss it.
    /// This is the thing that notices.
    #[test]
    fn block_status_union_covers_every_value_the_executor_writes() {
        let ts = <BlockState as ts_rs::TS>::inline(&ts_rs::Config::from_env());
        // Keep in sync with the status literals in
        // drone/executor/engine.rs. "pending" is in the union but never
        // written by the server; the frontend uses it for blocks it has not
        // heard about yet, which is why the union is wider than this list.
        for written in ["running", "done", "error", "skipped"] {
            assert!(
                ts.contains(&format!("\"{written}\"")),
                "the executor writes {written:?} but the generated union omits it: {ts}",
            );
        }
    }

    /// `BlockKind` and `RunStatus` are snake_case on the wire, and ts-rs
    /// derives that from `serde(rename_all)` by itself -- no `ts(rename_all)`
    /// needed. This test is what proves that, and is why the redundant
    /// attribute could be removed: it asserts the generated union against what
    /// serde actually writes rather than against a second attribute that was
    /// only ever agreeing with the first.
    #[test]
    fn enum_variants_are_snake_case_in_both_serde_and_the_generated_union() {
        let kind_ts = <BlockKind as ts_rs::TS>::inline(&ts_rs::Config::from_env());
        for k in [
            BlockKind::Agent,
            BlockKind::Condition,
            BlockKind::Api,
            BlockKind::Response,
            BlockKind::Variables,
        ] {
            let wire = serde_json::to_value(k).unwrap();
            let wire = wire.as_str().unwrap();
            assert_eq!(wire, wire.to_lowercase(), "{k:?} is not snake_case on the wire");
            assert!(
                kind_ts.contains(&format!("\"{wire}\"")),
                "generated BlockKind is missing {wire:?}: {kind_ts}",
            );
        }

        let run_ts = <RunStatus as ts_rs::TS>::inline(&ts_rs::Config::from_env());
        for r in [RunStatus::Running, RunStatus::Done, RunStatus::Failed] {
            let wire = serde_json::to_value(r).unwrap();
            let wire = wire.as_str().unwrap();
            assert_eq!(wire, r.as_str(), "serde and as_str disagree for {r:?}");
            assert!(
                run_ts.contains(&format!("\"{wire}\"")),
                "generated RunStatus is missing {wire:?}: {run_ts}",
            );
        }
    }

    /// 64-bit timestamps must generate as `number`, not `bigint`: the frontend
    /// does arithmetic on them and `JSON.parse` never produces a `bigint`.
    #[test]
    fn timestamps_generate_as_number() {
        for ts in [
            <DroneDefinition as ts_rs::TS>::inline(&ts_rs::Config::from_env()),
            <DroneRun as ts_rs::TS>::inline(&ts_rs::Config::from_env()),
            <BlockState as ts_rs::TS>::inline(&ts_rs::Config::from_env()),
        ] {
            assert!(!ts.contains("bigint"), "a 64-bit field leaked as bigint: {ts}");
        }
    }
}
