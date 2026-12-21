// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
//! Drones own their triggers; Jobs become Runs; prompt-only jobs become one-step drones
//! (docs/specs/SPEC_DRONES_OWN_TRIGGERS_RUNS_2026_12_20.md §5). Moves, once, in the shared store:
//! - a job whose action is `drone` moves its trigger, policy, caps and ownership into that drone's `triggers` (keeping
//!   the job id as the trigger id), keeping the `db_jobs` row as the scheduler's engine row with the same id;
//!   a `manual` job with no constraint folds into the drone's By hand (its row is removed, its ledger history stays);
//! - a job whose action is `message`, `task` or `spawn` becomes a one-step drone with its trigger (id = old job id);
//! - a job whose drone is missing stops firing and stays readable as history ("drone missing");
//! - every old job id maps to its trigger/drone in `db_drone_trigger_aliases`.
//!
//! Idempotent: a second run finds the trigger on its drone / the row already a drone row and changes nothing.
//! Frozen copies of the row and graph mapping live here on purpose (migrations/mod.rs): later changes to live helpers must
//! not change what this migration writes.

use std::collections::HashMap;

use rusqlite::Connection;
use serde_json::{json, Map, Value};

use crate::backend::jobs::definition::{Action, EventTrigger, Policy};
use crate::backend::storage::cron::CronJob;
use crate::backend::storage::drone_store::DroneStore;
use crate::backend::storage::drone_types::{
    DroneDefinition, DroneGraph, DroneTrigger, DroneViewport, FlowEdge, FlowNode, NodePosition,
};
use crate::backend::storage::store::Store;

use super::{Migration, MigrationContext, MigrationError, MigrationScope, VerifyOutcome};

pub struct M0056DroneTriggers;

impl Migration for M0056DroneTriggers {
    fn id(&self) -> &'static str {
        "0056_drone_triggers"
    }

    fn scope(&self) -> MigrationScope {
        MigrationScope::Channel
    }

    fn description(&self) -> &'static str {
        "Move jobs into their drones' triggers, and prompt/task/spawn jobs into one-step drones"
    }

    fn up(&self, ctx: &MigrationContext) -> Result<(), MigrationError> {
        if !ctx.shared_store_path.exists() {
            return Ok(());
        }
        migrate(&ctx.shared_store_path, Some(ctx.channel_store_path.as_path())).map_err(MigrationError)
    }

    fn verify(&self, ctx: &MigrationContext) -> VerifyOutcome {
        if !ctx.shared_store_path.exists() {
            return VerifyOutcome::Ok("no shared store".into());
        }
        match leftovers(&ctx.shared_store_path) {
            Ok(0) => match invalid_triggers(&ctx.shared_store_path) {
                Ok(bad) if bad.is_empty() => {
                    VerifyOutcome::Ok("every job is a drone trigger or a drone row; no old job action left; stored triggers validate".into())
                }
                Ok(bad) => VerifyOutcome::Mismatch(format!("{} stored trigger(s) do not validate: {}", bad.len(), bad[0])),
                Err(e) => VerifyOutcome::Error(e),
            },
            Ok(n) => VerifyOutcome::Mismatch(format!("{n} job(s) are not moved into a drone's triggers")),
            Err(e) => VerifyOutcome::Error(e),
        }
    }
}

/// Frozen copy of `DroneTrigger::from_job` as of 0.60.x.
fn trigger_from_job(job: &CronJob) -> DroneTrigger {
    let kind = if job.trigger_kind.is_empty() { "cron" } else { job.trigger_kind.as_str() };
    let mut policy = job.policy.clone();
    policy.catch_up = crate::backend::jobs::definition::CatchUp::from_column(&job.catch_up);
    // A trigger's action is a Drone now, and a Drone action has no retries; old message/task/spawn jobs may carry them.
    policy.retries = 0;
    let event = if kind == "event" {
        serde_json::from_value::<EventTrigger>(job.trigger_event.clone()).unwrap_or(EventTrigger {
            source: String::new(),
            filter: Map::new(),
            delay: 0,
            max_per_hour: 30,
        })
    } else {
        EventTrigger { source: String::new(), filter: Map::new(), delay: 0, max_per_hour: 30 }
    };
    let run_on = if job.action_kind == "drone" {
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
        source: event.source,
        filter: event.filter,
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

/// A manual job with no constraint folds into its drone's By hand.
fn constrained_manual(job: &CronJob) -> bool {
    let kind = if job.trigger_kind.is_empty() { "cron" } else { job.trigger_kind.as_str() };
    if kind != "manual" {
        return true;
    }
    let mut policy = job.policy.clone();
    policy.catch_up = crate::backend::jobs::definition::CatchUp::from_column(&job.catch_up);
    policy != Policy::default()
        || job.max_fires.is_some()
        || job.max_age_secs.is_some()
        || !job.outputs.is_empty()
        || !job.secrets.is_empty()
        || !job.params.is_empty()
        || job.template.is_some()
        || matches!(serde_json::from_value::<Action>(job.action.clone()), Ok(Action::Drone { run_on: Some(_), .. }))
}

/// Frozen copy of `one_step_graph` as of 0.60.x (the step plus the required Response node). A prompt job's step is a
/// Message block to the agent it messaged (the normal delivery path).
fn one_step_graph(job: &CronJob) -> DroneGraph {
    let response = |act: FlowNode, template: &str| {
        let out = FlowNode {
            id: "out".into(),
            position: NodePosition { x: 280.0, y: 0.0 },
            data: json!({ "kind": "response", "template": template }),
            node_type: None,
        };
        DroneGraph {
            nodes: vec![act, out],
            edges: vec![FlowEdge { id: "e1".into(), source: "act".into(), target: "out".into(), source_handle: None, target_handle: None }],
        }
    };
    let action = serde_json::from_value::<Action>(job.action.clone()).ok();
    match action {
        Some(Action::Task { title, payload, target }) => response(
            FlowNode {
                id: "act".into(),
                position: NodePosition { x: 0.0, y: 0.0 },
                data: json!({ "kind": "task", "title": title, "body": payload, "target": target }),
                node_type: None,
            },
            "{{act.task}}",
        ),
        Some(Action::Spawn { leader, brief, model, account, keep_worker }) => response(
            FlowNode {
                id: "act".into(),
                position: NodePosition { x: 0.0, y: 0.0 },
                data: json!({ "kind": "spawn", "leader": leader, "brief": brief, "model": model, "account": account, "keep_worker": keep_worker }),
                node_type: None,
            },
            "{{act.block_id}}",
        ),
        Some(Action::Message { to, brief }) => {
            let target = if job.target_uid.is_empty() { to } else { job.target_uid.clone() };
            message_one_step(&target, &brief)
        }
        _ => {
            let target = if job.target_uid.is_empty() { job.target.clone() } else { job.target_uid.clone() };
            message_one_step(&target, &job.prompt)
        }
    }
}

fn message_one_step(target: &str, prompt: &str) -> DroneGraph {
    let act = FlowNode {
        id: "act".into(),
        position: NodePosition { x: 0.0, y: 0.0 },
        data: json!({ "kind": "message", "to": target, "body": prompt, "reply": "ok" }),
        node_type: None,
    };
    let out = FlowNode {
        id: "out".into(),
        position: NodePosition { x: 280.0, y: 0.0 },
        data: json!({ "kind": "response", "template": "{{act.id}}" }),
        node_type: None,
    };
    DroneGraph {
        nodes: vec![act, out],
        edges: vec![FlowEdge { id: "e1".into(), source: "act".into(), target: "out".into(), source_handle: None, target_handle: None }],
    }
}

fn write_canonical(v: &Value, out: &mut String) {
    match v {
        Value::Object(map) => {
            let mut keys: Vec<&String> = map.keys().collect();
            keys.sort();
            out.push('{');
            for (i, k) in keys.into_iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                out.push_str(&serde_json::to_string(k).unwrap_or_default());
                out.push(':');
                write_canonical(&map[k], out);
            }
            out.push('}');
        }
        Value::Array(items) => {
            out.push('[');
            for (i, item) in items.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                write_canonical(item, out);
            }
            out.push(']');
        }
        other => out.push_str(&other.to_string()),
    }
}

/// The same hash `drone::versions::graph_hash` gives a graph (canonical JSON, SHA-256 hex).
fn graph_hash(graph: &crate::backend::storage::drone_types::DroneGraph) -> String {
    use sha2::Digest;
    let value = serde_json::to_value(graph).unwrap_or(Value::Null);
    let mut canonical = String::new();
    write_canonical(&value, &mut canonical);
    hex::encode(sha2::Sha256::digest(canonical.as_bytes()))
}

fn alias(conn: &Connection, old_job_id: &str, trigger_id: &str, drone_id: &str, now_ms: i64) -> Result<(), String> {
    conn.execute(
        "INSERT INTO db_drone_trigger_aliases (old_job_id, trigger_id, drone_id, created_at)
         VALUES (?1, ?2, ?3, ?4)
         ON CONFLICT(old_job_id) DO UPDATE SET trigger_id = excluded.trigger_id, drone_id = excluded.drone_id",
        rusqlite::params![old_job_id, trigger_id, drone_id, now_ms],
    )
    .map_err(|e| format!("drone_triggers: alias: {e}"))?;
    Ok(())
}

/// Make the one-step drone for a message/task/spawn job, with its trigger, first version, old agent owner and the row
/// pointing at it. Returns the drone stored.
fn convert_one_step_job(store: &Store, job: &CronJob, now_ms: i64) -> Result<DroneDefinition, String> {
    let graph = one_step_graph(job);
    let trigger = trigger_from_job(job);
    let new_id = uuid::Uuid::new_v4().to_string();
    let drone = DroneDefinition {
        id: new_id.clone(),
        name: job.name.clone(),
        description: String::new(),
        graph,
        viewport: DroneViewport::default(),
        triggers: Some(vec![trigger]),
        created_at: now_ms,
        updated_at: now_ms,
    };
    store.drone_upsert(&drone).map_err(|e| format!("drone_triggers: one-step drone: {e}"))?;
    // A first saved version, like any save through upsert_drone_as makes, so the new one-step drone is editable and
    // pinnable in the builder.
    {
        let triggers_json = serde_json::to_string(drone.triggers()).unwrap_or_else(|_| "[]".to_string());
        let graph_json = serde_json::to_string(&drone.graph).unwrap_or_else(|_| "{}".to_string());
        let hash = graph_hash(&drone.graph);
        store
            .conn()
            .lock()
            .unwrap()
            .execute(
                "INSERT OR IGNORE INTO db_drone_versions (drone_id, version, graph, hash, triggers, saved_at, saved_by)
                 VALUES (?1, 1, ?2, ?3, ?4, ?5, 'migration')",
                rusqlite::params![new_id, graph_json, hash, triggers_json, now_ms],
            )
            .map_err(|e| format!("drone_triggers: one-step version: {e}"))?;
    }
    // Keep the old job's agent ownership on the one-step drone (person-made jobs stay person-made).
    let slug = job.created_by.trim().to_ascii_lowercase();
    if !job.created_by_uid.trim().is_empty() && !slug.is_empty() && slug != "operator" && slug != "scheduler" {
        store
            .conn()
            .lock()
            .unwrap()
            .execute(
                "INSERT OR IGNORE INTO db_drone_access (drone_id, agent, kind, set_at, set_by) VALUES (?1, ?2, 'owner', ?3, 'migration')",
                rusqlite::params![new_id, slug, now_ms],
            )
            .map_err(|e| format!("drone_triggers: one-step owner: {e}"))?;
    }
    let mut updated = job.clone();
    updated.action_kind = "drone".to_string();
    updated.action = json!({ "kind": "drone", "drone_id": new_id });
    store.cron_update_definition(&updated).map_err(|e| format!("drone_triggers: one-step row: {e}"))?;
    Ok(drone)
}

fn migrate(shared: &std::path::Path, _channel_store: Option<&std::path::Path>) -> Result<(), String> {
    let store = Store::open_shared(shared).map_err(|e| format!("drone_triggers: open the shared store: {e}"))?;
    let jobs = store.cron_list().map_err(|e| format!("drone_triggers: jobs: {e}"))?;
    let drones = store.drone_list().map_err(|e| format!("drone_triggers: drones: {e}"))?;
    let now_ms = agentmux_common::time::now_ms();
    let mut by_id: HashMap<String, DroneDefinition> = drones.into_iter().map(|d| (d.id.clone(), d)).collect();
    let mut moved_triggers = 0usize;
    let mut one_step = 0usize;
    for job in &jobs {
        let kind = if job.action_kind.is_empty() { "message" } else { job.action_kind.as_str() };
        match kind {
            "drone" => {
                let drone_id = job.action.get("drone_id").and_then(Value::as_str).unwrap_or("").trim().to_string();
                if let Some(drone) = by_id.get_mut(&drone_id) {
                    if !constrained_manual(job) {
                        // Fold into By hand: drop the row so no scheduler fires it; history and the alias stay.
                        store.cron_delete(&job.id).map_err(|e| format!("drone_triggers: fold manual: {e}"))?;
                        alias(&store.conn().lock().unwrap(), &job.id, "", &drone_id, now_ms)?;
                        continue;
                    }
                    let trigger = trigger_from_job(job);
                    let triggers = drone.triggers.get_or_insert_with(Vec::new);
                    if !triggers.iter().any(|t| t.id == trigger.id) {
                        triggers.push(trigger.clone());
                        moved_triggers += 1;
                    }
                    // The engine row points at the drone it runs.
                    if job.action_kind != "drone" || job.action.get("drone_id").and_then(Value::as_str) != Some(drone_id.as_str()) {
                        let mut updated = job.clone();
                        updated.action_kind = "drone".to_string();
                        updated.action = json!({ "kind": "drone", "drone_id": drone_id, "run_on": trigger.run_on.clone() });
                        store.cron_update_definition(&updated).map_err(|e| format!("drone_triggers: update row: {e}"))?;
                    }
                    alias(&store.conn().lock().unwrap(), &job.id, &trigger.id, &drone_id, now_ms)?;
                } else {
                    // The drone is gone: keep the row readable as history, never fire it.
                    if job.enabled || job.paused_reason != "drone missing" {
                        store
                            .cron_pause_with_reason(&job.id, "drone missing")
                            .map_err(|e| format!("drone_triggers: pause missing drone row: {e}"))?;
                    }
                    alias(&store.conn().lock().unwrap(), &job.id, &job.id, &drone_id, now_ms)?;
                }
            }
            "message" | "task" | "spawn" => {
                // Already converted by an earlier run (a drone carries a trigger with this job id): nothing to do.
                let done = by_id.values().any(|d| d.triggers().iter().any(|t| t.id == job.id));
                if done {
                    alias(&store.conn().lock().unwrap(), &job.id, &job.id, "", now_ms)?;
                    continue;
                }
                let drone = convert_one_step_job(&store, job, now_ms)?;
                alias(&store.conn().lock().unwrap(), &job.id, &job.id, &drone.id, now_ms)?;
                by_id.insert(drone.id.clone(), drone);
                one_step += 1;
            }
            _ => {}
        }
    }
    // Write the updated trigger lists back onto the drones (without a version bump).
    for (id, drone) in &by_id {
        let triggers = drone.triggers();
        if triggers.is_empty() {
            continue;
        }
        let text = serde_json::to_string(triggers).unwrap_or_else(|_| "[]".to_string());
        store
            .conn()
            .lock()
            .unwrap()
            .execute("UPDATE db_drone_definitions SET triggers = ?2 WHERE id = ?1", rusqlite::params![id, text])
            .map_err(|e| format!("drone_triggers: save triggers of {id}: {e}"))?;
    }
    if moved_triggers > 0 || one_step > 0 {
        tracing::info!(moved_triggers, one_step, "drone_triggers: jobs moved into drone triggers / one-step drones");
    }
    Ok(())
}

/// Stored drone triggers whose definition does not validate as a trigger of a Drone action (read-only).
fn invalid_triggers(shared: &std::path::Path) -> Result<Vec<String>, String> {
    let store = Store::open_shared(shared).map_err(|e| format!("drone_triggers: open: {e}"))?;
    let drones = store.drone_list().map_err(|e| format!("drone_triggers: drones: {e}"))?;
    let now = agentmux_common::time::now_ms();
    let mut bad = Vec::new();
    for d in &drones {
        for t in d.triggers() {
            if let Err(e) = t.validate(&d.id, false, now) {
                bad.push(format!("{}: {}: {e}", d.name, t.id));
            }
        }
    }
    Ok(bad)
}

/// Rows that still look like the old job model (read-only).
fn leftovers(shared: &std::path::Path) -> Result<usize, String> {
    let store = Store::open_shared(shared).map_err(|e| format!("drone_triggers: open: {e}"))?;
    let jobs = match store.cron_list() {
        Ok(j) => j,
        Err(e) => return Err(format!("drone_triggers: jobs: {e}")),
    };
    let drones = store.drone_list().map_err(|e| format!("drone_triggers: drones: {e}"))?;
    let mut n = 0usize;
    for job in &jobs {
        let kind = if job.action_kind.is_empty() { "message" } else { job.action_kind.as_str() };
        match kind {
            "drone" => {
                let drone_id = job.action.get("drone_id").and_then(Value::as_str).unwrap_or("").trim();
                match drones.iter().find(|d| d.id == drone_id) {
                    Some(d) => {
                        if !d.triggers().iter().any(|t| t.id == job.id) {
                            n += 1;
                        }
                    }
                    None => {
                        if job.enabled {
                            n += 1;
                        }
                    }
                }
            }
            "message" | "task" | "spawn" => n += 1,
            _ => {}
        }
    }
    Ok(n)
}

#[cfg(test)]
mod unit_tests {
    use super::*;
    use crate::backend::storage::cron::CronJob;

    #[test]
    fn manual_constraints_are_kept() {
        let mut job = CronJob { id: "j1".into(), name: "n".into(), trigger_kind: "manual".into(), enabled: true, ..Default::default() };
        assert!(!constrained_manual(&job));
        job.max_fires = Some(3);
        assert!(constrained_manual(&job));
        job.max_fires = None;
        job.policy.timeout_minutes = Some(5);
        assert!(constrained_manual(&job));
    }

    #[test]
    fn a_message_job_becomes_a_message_step_and_response() {
        let job = CronJob { id: "j1".into(), name: "nightly".into(), prompt: "say hi".into(), target: "agent-b".into(), ..Default::default() };
        let g = one_step_graph(&job);
        assert_eq!(g.nodes.len(), 2);
        assert_eq!(g.nodes[0].data["kind"], "message");
        assert_eq!(g.nodes[0].data["to"], "agent-b");
        assert_eq!(g.nodes[0].data["body"], "say hi");
        assert_eq!(g.nodes[0].data["reply"], "ok");
        assert_eq!(g.nodes[1].data["kind"], "response");
    }

    #[test]
    fn a_legacy_jobs_retries_are_clamped_for_its_trigger() {
        let mut job = CronJob { id: "j1".into(), name: "n".into(), trigger_kind: "manual".into(), enabled: true, ..Default::default() };
        job.policy.retries = 3;
        let t = trigger_from_job(&job);
        assert_eq!(t.policy.retries, 0);
        assert!(t.validate("d1", false, agentmux_common::time::now_ms()).is_ok());
    }

    #[test]
    fn a_task_job_becomes_a_task_step() {
        let job = CronJob {
            id: "j1".into(),
            name: "file".into(),
            action_kind: "task".into(),
            action: json!({ "kind": "task", "title": "T", "payload": "B", "target": "agent-c" }),
            ..Default::default()
        };
        let g = one_step_graph(&job);
        assert_eq!(g.nodes[0].data["kind"], "task");
        assert_eq!(g.nodes[0].data["title"], "T");
        assert_eq!(g.nodes[0].data["body"], "B");
    }
}

#[cfg(test)]
#[path = "m0056_drone_triggers_tests.rs"]
mod tests;
