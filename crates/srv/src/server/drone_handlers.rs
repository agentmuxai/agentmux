// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! WSH RPC handlers for the Drone pane (issue #753 Phase 1).
//!
//! Commands:
//!   * `listdrones`       → `Vec<DroneDefinition>`
//!   * `getdrone`         → `Option<DroneDefinition>`
//!   * `upsertdrone`      → `DroneDefinition` (echoed back, normalized)
//!   * `deletedrone`      → `{ deleted: bool }`
//!   * `rundrone`         → `{ run_id: String }` (synchronous; SSE
//!                              streaming added in Phase 1 PR-4)
//!   * `getdronerun`      → `Option<DroneRun>` (one run by id, however old)
//!   * `listdroneruns`    → `Vec<DroneRun>`
//!
//! Run streaming: the executor emits `RunEvent`s over an mpsc channel.
//! Phase 1 of this PR drains the channel server-side and stores the
//! final block-state snapshot in `db_drone_runs`. A future commit
//! will tee the channel to the renderer via the existing `mps` event
//! broker so `RunPanel` shows live per-block status.

use std::collections::HashMap;
use std::sync::Arc;

use serde::{Deserialize, Serialize};

use crate::backend::rpc_types::{
    COMMAND_DELETE_DRONE, COMMAND_GET_DRONE, COMMAND_GET_DRONE_RUN, COMMAND_GET_DRONE_STATE, COMMAND_LIST_DRONE_CARDS,
    COMMAND_LIST_DRONES, COMMAND_GET_DRONE_PAYLOAD_SCHEMA, COMMAND_LIST_DRONE_RUNS, COMMAND_REPLAY_DRONE_RUN,
    COMMAND_RESOLVE_DRONE_RUN, COMMAND_RESUME_DRONE_WAIT, COMMAND_RUN_DRONE, COMMAND_UPSERT_DRONE,
};
use crate::server::AppState;
use crate::backend::rpc::actor::{actor_of, Actor};
use crate::backend::rpc::engine::WshRpcEngine;
use crate::backend::rpc_types::RpcContext;
use crate::backend::drone_decision::{self, Decision};
use crate::drone::executor::{run_drone_with_capacity, RunEvent};
use crate::drone::access::DroneAccessStore;
use crate::drone::storage::DroneStore;
use crate::drone::types::{RunStatus, DroneDefinition, DroneRun};
use crate::drone::checkpoint::GraphRef;
use crate::drone::recorder::Persist;
use crate::drone::versions::{graph_hash, revision_of, DroneVersionStore, Pin};

/// Request for `listdrones`, which ignores its payload.
///
/// Registered as `Option<Self>`: the stub sends `{}` and a client that omits
/// `data` sends `null`, and serde accepts each of those from only one of
/// `()` and a struct. `Option<Self>` takes both.
#[derive(Debug, Default, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct ListDronesReq {}

#[derive(Debug, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct GetDroneReq {
    pub id: String,
}

/// Request for `getdronerun`: the trace row (`db_drone_runs.id`) a Runs detail shows.
#[derive(Debug, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct GetDroneRunReq {
    pub run_id: String,
}

#[derive(Debug, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct DeleteDroneReq {
    pub id: String,
}

#[derive(Debug, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct RunDroneReq {
    pub drone_id: String,
    /// What the run starts with, read as `{{trigger.*}}`. At most 64 KB.
    #[serde(default)]
    #[ts(type = "unknown", optional)]
    pub input: Option<serde_json::Value>,
}

#[derive(Debug, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct ListRunsReq {
    pub drone_id: String,
    /// `serde(default)`, so a caller may omit it -- which ts-rs cannot express
    /// on a non-`Option` field. The stub derives `ListDroneRunsInput` from the
    /// generated type to restore that; see the comment there.
    #[serde(default = "default_limit")]
    #[ts(type = "number")]
    pub limit: i64,
}

fn default_limit() -> i64 {
    50
}

/// Hard cap on `ListRunsReq.limit` — guards against a malicious or
/// buggy client passing e.g. `i64::MAX` and pulling the entire run
/// history (DoS / memory blow-up). 200 covers any plausible UI page
/// size with headroom; Phase 2 pagination cursor work will move this
/// to client-driven slicing. (kimi P1 on PR #755.)
const MAX_LIST_LIMIT: i64 = 200;

#[derive(Debug, Serialize, Deserialize, ts_rs::TS)]
#[ts(rename = "DeleteDroneResp")]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct DeleteResp {
    pub deleted: bool,
}

#[derive(Debug, Serialize, Deserialize, ts_rs::TS)]
#[ts(rename = "RunDroneResp")]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct RunResp {
    pub run_id: String,
}

/// How a drone's newest run went.
#[derive(Debug, Clone, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct DroneLastRun {
    pub status: String,
    /// When it ended, in ms; 0 while it is still running.
    #[ts(type = "number")]
    pub ended_at: i64,
}

/// What a card of "My drones" says beyond the drone itself.
#[derive(Debug, Clone, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct DroneCardInfo {
    pub id: String,
    /// The id of the agent that made it; empty when a person made it or no record says.
    pub owner: String,
    /// How many of the jobs that run it are on.
    pub enabled_jobs: u32,
    /// Its newest run, if it has run.
    pub last_run: Option<DroneLastRun>,
}

/// Where a drone stands in the store: the revision of what is saved, and who saved it and when. The Drone pane reads it to tell
/// whether the drone it has open was changed by someone else (an agent saves through the Drone tool).
#[derive(Debug, Clone, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct DroneStateInfo {
    /// The revision of the saved name, description and graph (what `Drone get` says).
    pub revision: String,
    /// Who saved it last: `operator`, or `agent:<id>`.
    pub saved_by: String,
    /// When, in ms; 0 when no version is recorded.
    #[ts(type = "number")]
    pub saved_at: i64,
}

/// `getdronestate`.
pub(crate) fn get_drone_state(state: &AppState, cmd: GetDroneReq) -> Result<DroneStateInfo, String> {
    let drone = state.id_store.drone_get(&cmd.id).map_err(|e| format!("getdronestate: {e}"))?.ok_or_else(|| format!("getdronestate: no drone {}", cmd.id))?;
    let latest = state.id_store.version_list(&cmd.id, 1).ok().and_then(|rows| rows.into_iter().next());
    Ok(DroneStateInfo {
        revision: crate::drone::versions::revision_of(&drone),
        saved_by: latest.as_ref().map(|l| l.saved_by.clone()).unwrap_or_default(),
        saved_at: latest.map(|l| l.saved_at).unwrap_or(0),
    })
}

/// `listdronecards`: one entry per saved drone, for the Drone pane's landing view.
pub(crate) fn list_drone_cards(state: &AppState) -> Result<Vec<DroneCardInfo>, String> {
    Ok(crate::server::drone_agent::cards(state, &list_drones(state)?))
}

/// `listdrones`: drone definitions live in the global shared store.
pub(crate) fn list_drones(state: &AppState) -> Result<Vec<DroneDefinition>, String> {
    // Drone definition CRUD — routed to id_store (global shared store).
    let list = state
        .id_store
        .drone_list()
        .map_err(|e| format!("listdrones: {e}"))?;
    Ok(list)
}

/// `getdrone`.
pub(crate) fn get_drone(state: &AppState, cmd: GetDroneReq) -> Result<Option<DroneDefinition>, String> {
    let row = state
        .id_store
        .drone_get(&cmd.id)
        .map_err(|e| format!("getdrone: {e}"))?;
    Ok(row)
}

/// Who the record names for a call, taken from the connection and never from the request: the person's window
/// is `operator`, an agent is `agent:<id>` (so no agent id can read as `operator`), and a connection that is
/// neither says what it is.
pub(crate) fn recorded_as(ctx: &RpcContext) -> String {
    let actor = actor_of(ctx);
    if actor.is_operator() {
        "operator".to_string()
    } else {
        actor.label()
    }
}

/// The starter a run's ledger row names, when it is not the person's window: that window is the ledger's own
/// default (the operator).
pub(crate) fn run_started_by(ctx: &RpcContext) -> Option<String> {
    match actor_of(ctx) {
        Actor::Operator => None,
        other => Some(other.label()),
    }
}

/// `upsertdrone` for a save the person's own client makes, or one no caller asked for (a template installed on
/// the person's say): its version is the operator's.
pub(crate) fn upsert_drone(state: &AppState, cmd: DroneDefinition) -> Result<DroneDefinition, String> {
    upsert_drone_as(state, cmd, crate::backend::jobs::BY_OPERATOR)
}

/// `upsertdrone` as a client sends it. A drone that was read says when it was last saved (`updated_at`), and the save is
/// refused when it has been saved since, or deleted: a window that stayed open meanwhile neither overwrites the newer
/// version nor brings a deleted drone back.
pub(crate) fn upsert_drone_from_client(state: &AppState, cmd: DroneDefinition, saved_by: &str) -> Result<DroneDefinition, String> {
    // The drone compared is the one saved over: an agent's change takes the same lock.
    let _one_at_a_time = super::drone_agent::CHANGING.lock().unwrap_or_else(|e| e.into_inner());
    if !cmd.id.is_empty() && cmd.updated_at != 0 {
        match state.id_store.drone_get(&cmd.id) {
            Ok(Some(stored)) if stored.updated_at != cmd.updated_at => return Err("upsertdrone: drone-changed: it has been saved since it was read".to_string()),
            Ok(Some(_)) => {}
            Ok(None) => return Err("upsertdrone: drone-deleted: it is not there any more".to_string()),
            Err(e) => return Err(format!("upsertdrone: {e}")),
        }
    }
    upsert_drone_as(state, cmd, saved_by)
}

/// `upsertdrone`: stamps the times, mints an id for a new drone, and echoes the row back. The version is saved
/// as `saved_by`, which the registered handler takes from the connection (an agent's drone is shown as that
/// agent's).
pub(crate) fn upsert_drone_as(state: &AppState, mut cmd: DroneDefinition, saved_by: &str) -> Result<DroneDefinition, String> {
    // A person's window is the operator: an older caller that passes its display label is saved as the operator too.
    let saved_by = if saved_by.trim().starts_with("person:") { "operator" } else { saved_by };
    let now = now_ms();
    if cmd.created_at == 0 {
        cmd.created_at = now;
    }
    cmd.updated_at = now;
    if cmd.id.is_empty() {
        cmd.id = uuid::Uuid::new_v4().to_string();
    }
    // An agent that makes a drone owns it. A save of a drone that is there already never changes its owner.
    let is_new = !matches!(state.id_store.drone_get(&cmd.id), Ok(Some(_)));
    super::drone_triggers::normalize(state, &mut cmd, saved_by)?;
    // The graph and its enabled triggers must still pass where the trigger was turned on.
    super::drone_turn_on::graph_allowed(state, &cmd)?;
    // The definition and its version are one immediate transaction, so a
    // concurrent save cannot leave the stored definition on a graph newer than
    // the one `Latest` returns.
    match state.id_store.drone_save_with_version(&cmd, saved_by, now) {
        Ok(Ok(_)) => {}
        // A failed version save must not undo the definition: a drone that
        // cannot be edited is worse than one missing its latest version.
        Ok(Err(e)) => tracing::warn!(
            drone_id = %cmd.id,
            error = %e,
            "upsertdrone: the definition was saved but its version was not"
        ),
        Err(e) => return Err(format!("upsertdrone: {e}")),
    }
    if let (true, Some(agent)) = (is_new, saved_by.strip_prefix("agent:")) {
        if let Err(e) = state.id_store.access_set_owner(&cmd.id, agent, now) {
            // Without an owner the agent's own fires take the countdown: slower, never wider.
            tracing::warn!(drone_id = %cmd.id, error = %e, "upsertdrone: the drone was saved but its owner was not");
        }
    }
    // Reconcile the scheduler's rows with the saved triggers (they are the drone's own; the rows are the engine's).
    if let Err(e) = super::drone_triggers::sync(state, &cmd) {
        tracing::warn!(drone_id = %cmd.id, error = %e, "upsertdrone: triggers synced failed");
        return Err(e);
    }
    state.broker.publish_event::<crate::backend::mps_events::DronesChanged>(&(), vec![], 0);
    Ok(cmd)
}

/// `deletedrone` for a delete no connection asked for, or the person's own.
#[cfg(test)]
pub(crate) fn delete_drone(state: &AppState, cmd: DeleteDroneReq) -> Result<DeleteResp, String> {
    delete_drone_as(state, cmd, crate::backend::jobs::BY_OPERATOR)
}

/// `deletedrone` with who deleted it: the log line names the connection's label (`agent:<id>` for an agent), never
/// what the request says.
pub(crate) fn delete_drone_as(state: &AppState, cmd: DeleteDroneReq, by: &str) -> Result<DeleteResp, String> {
    tracing::info!(drone_id = %cmd.id, by = %by, "deletedrone");
    let deleted = state
        .id_store
        .drone_delete(&cmd.id)
        .map_err(|e| format!("deletedrone: {e}"))?;
    // Stop and remove the drone's triggers with it. Its run history stays in Runs, marked with the drone gone.
    super::drone_triggers::remove_for_drone(state, &cmd.id);
    if let Err(e) = state.id_store.versions_delete_for(&cmd.id) {
        state.broker.publish_event::<crate::backend::mps_events::DronesChanged>(&(), vec![], 0);
        return Err(format!("deletedrone: the drone was deleted, but removing its versions failed: {e}"));
    }
    if let Err(e) = state.id_store.access_delete_for(&cmd.id) {
        tracing::warn!(drone_id = %cmd.id, error = %e, "deletedrone: the drone's owner and grants were not removed");
    }
    if deleted {
        state.broker.publish_event::<crate::backend::mps_events::DronesChanged>(&(), vec![], 0);
    }
    Ok(DeleteResp { deleted })
}

/// Persist a `running` placeholder row synchronously
/// BEFORE returning. Guarantees:
///   1. The frontend's `refreshRuns` (called right
///      after this RPC resolves) always sees the row,
///      no spawn-race against the drain (codex+reagent
///      P2 from earlier rounds).
///   2. The drain can run as a background spawn
///      again — so drones longer than the RPC
///      timeout (5s default) don't get their drain
///      truncated mid-flight (codex P1 v0.33.842).
///   3. Server-restart safety: an orphaned `running`
///      row signals "drain was interrupted" — a
///      future startup task can mark stale rows as
///      `interrupted` (cleaner than the prior
///      fire-and-forget that left no row at all).
pub(crate) fn insert_run_placeholder(state: &AppState, run_id: &str, drone_id: &str, started_at: i64) -> Result<(), String> {
    let placeholder = DroneRun {
        id: run_id.to_string(),
        drone_id: drone_id.to_string(),
        status: RunStatus::Running.as_str().to_string(),
        started_at,
        ended_at: 0,
        block_states: HashMap::new(),
        output: String::new(),
        error: String::new(),
    };
    state
        .mstore
        .drone_run_insert(&placeholder)
        .map_err(|e| format!("rundrone placeholder: {e}"))?;
    // No FK ties the run to its definition (m0038): if the drone
    // was deleted while this run started, take the row back out
    // rather than leave history for a drone that no longer exists.
    match state.id_store.drone_get(drone_id) {
        Ok(Some(_)) => {}
        // Only this run's own row: the drone's other runs belong
        // to the delete handler, which removes them itself.
        Ok(None) => {
            let _ = state.mstore.drone_run_delete(run_id);
            return Err(format!("rundrone: drone {drone_id} was deleted while the run started"));
        }
        // Can't tell (a lock or I/O error): keep the run and its
        // history rather than delete anything on a guess.
        Err(e) => tracing::warn!(drone_id = %drone_id, "rundrone: re-checking the drone failed: {e}"),
    }
    Ok(())
}

/// A run's row follows its wait: `needs_attention` with the reason when a step needs an
/// answer, `waiting` at a Wait block, `running` again once either is over. It keeps the steps current too: a step that
/// starts or ends is saved with the row, so a run still going shows how far it has got. `current` is the status the row
/// has now. Any other event leaves the row alone.
async fn note_attention(
    mstore: &crate::backend::storage::store::Store,
    (run_id, drone_id, started_at): (&str, &str, i64),
    ev: &RunEvent,
    final_states: &tokio::sync::Mutex<HashMap<String, crate::drone::types::BlockState>>,
    current: &mut (RunStatus, String),
) {
    match ev {
        RunEvent::NeedsAttention { reason, .. } => *current = (RunStatus::NeedsAttention, reason.clone()),
        RunEvent::AttentionAnswered { .. } | RunEvent::WaitEnded { .. } => *current = (RunStatus::Running, String::new()),
        RunEvent::Waiting { .. } => *current = (RunStatus::Waiting, String::new()),
        RunEvent::BlockStarted { .. } | RunEvent::BlockDone { .. } | RunEvent::BlockError { .. } | RunEvent::AgentSlot { .. } => {}
        _ => return,
    }
    let row = DroneRun {
        id: run_id.to_string(),
        drone_id: drone_id.to_string(),
        status: current.0.as_str().to_string(),
        started_at,
        ended_at: 0,
        block_states: final_states.lock().await.clone(),
        output: String::new(),
        error: current.1.clone(),
    };
    if let Err(e) = mstore.drone_run_update(&row) {
        tracing::warn!(run_id, error = %e, "drone_run_update failed");
    }
}

/// The ledger's row of a run follows its question: the operator is told when it asks, and the row says that it waits until
/// it is answered.
fn note_question(state: &AppState, ledger_run: &Option<(Arc<crate::backend::jobs::RunLedger>, String)>, drone_id: &str, ev: &RunEvent) {
    let Some((ledger, ledger_id)) = ledger_run else { return };
    match ev {
        RunEvent::NeedsAttention { .. } => {
            let name = state.id_store.drone_get(drone_id).ok().flatten().map(|d| d.name).unwrap_or_default();
            ledger.run_asks(ledger_id, &name, now_ms());
        }
        RunEvent::AttentionAnswered { .. } => ledger.run_answered(ledger_id),
        _ => {}
    }
}

/// Close the job ledger row of a Drone run: a one-step Message drone hands completion to the receiver's turn; a
/// one-step Spawn drone records its worker and follows the worker's turn before closing, so closing the run reaps it
/// only then, unless it is kept.
fn close_ledger_run(
    spends: bool,
    ledger_run: &Option<(Arc<crate::backend::jobs::RunLedger>, String)>,
    row: &DroneRun,
    last_status: RunStatus,
    one_step_message: bool,
    one_step_spawn: bool,
) {
    let Some((ledger, ledger_id)) = ledger_run else { return };
    // Its message is kept until the agent acts on it: the hold says how the run goes on (`jekt_queued`).
    if ledger.keeps_message(ledger_id) {
        return;
    }
    // A one-step Spawn drone (a migrated spawn job) records its worker so closing the run reaps it unless keep_worker
    // is set, and follows the worker's turn before closing (as the old spawn action did), so it isn't reaped at once.
    // Other drones' Spawn steps leave their workers alone (the worker link is only for the old spawn job's lifecycle).
    if one_step_spawn {
        if let Some(out) = row
            .block_states
            .values()
            .find_map(|b| b.output.as_ref().filter(|o| o.get("spawned").and_then(serde_json::Value::as_bool) == Some(true)))
        {
            if let Some(block_id) = out.get("block_id").and_then(serde_json::Value::as_str).filter(|s| !s.is_empty()) {
                let def_id = out.get("agent_id").and_then(serde_json::Value::as_str).unwrap_or("");
                let keep = out.get("keep").and_then(serde_json::Value::as_bool).unwrap_or(false);
                ledger.note_worker(ledger_id, block_id, def_id, keep);
                if last_status == RunStatus::Done {
                    ledger.follow_message_delivery(ledger_id, def_id, block_id, row.started_at);
                    return;
                }
            }
        }
    }
    // A one-step Message drone hands completion to the receiver's turn, as the old message action did.
    if last_status == RunStatus::Done && one_step_message {
        if let Some(block_id) = row
            .block_states
            .values()
            .find_map(|b| b.output.as_ref().and_then(|o| o.get("block_id")).and_then(serde_json::Value::as_str))
            .filter(|s| !s.is_empty())
        {
            let target_uid = ledger.store().job_run_get(ledger_id).ok().flatten().map(|r| r.target_agent_uid).unwrap_or_default();
            ledger.follow_message_delivery(ledger_id, &target_uid, block_id, row.started_at);
            return;
        }
    }
    if last_status == RunStatus::Cancelled {
        ledger.drone_stopped(ledger_id, &row.block_states, &row.error);
    } else {
        ledger.drone_finished(ledger_id, last_status == RunStatus::Done, &row.block_states, &row.error);
    }
    if nothing_to_spend(spends, row) {
        ledger.drone_spent_nothing(ledger_id);
    }
}

/// Whether this run cannot have spent anything: no step of the graph it ran starts an agent, and none said a cost.
fn nothing_to_spend(spends: bool, row: &DroneRun) -> bool {
    !spends && row.block_states.values().all(|b| b.output.as_ref().is_none_or(|o| o.get("cost_usd").is_none()))
}

/// What the graph a run executes does, read before the run: the saved drone may differ by the time it ends.
pub(crate) struct GraphFacts {
    pub reads_vault: bool,
    pub spends: bool,
}

impl GraphFacts {
    pub(crate) fn of(state: &AppState, graph: &crate::drone::types::DroneGraph) -> Self {
        GraphFacts {
            reads_vault: !crate::server::drone_agent::tree_entries(state, graph).is_empty(),
            spends: crate::server::drone_agent::why_graph_spends(state, graph).is_some(),
        }
    }
}

/// The action kind of a one-step drone (`act` plus its Response), or `None` for any other graph.
pub(crate) fn one_step_kind(graph: &crate::drone::types::DroneGraph) -> Option<String> {
    if graph.nodes.len() != 2 {
        return None;
    }
    graph
        .nodes
        .iter()
        .find(|n| n.id == "act")
        .and_then(|n| n.data.get("kind"))
        .and_then(serde_json::Value::as_str)
        .map(str::to_string)
}

/// [`one_step_kind`] for the drone saved under `drone_id`.
pub(crate) fn one_step_kind_of(state: &AppState, drone_id: &str) -> Option<String> {
    let drone = state.id_store.drone_get(drone_id).ok().flatten()?;
    one_step_kind(&drone.graph)
}

/// What a one-step Message job run's terminal event says, for the job's fire outcome.
pub(crate) struct RunOutcome {
    pub delivered: bool,
    pub block_id: Option<String>,
    pub error: String,
}

/// How a job's Drone run started: a general Drone is running in the background; a one-step Message drone waits for
/// its message step so the job's fire reports what the old message action did (delivered, missed or failed).
pub(crate) enum JobDroneStart {
    Started,
    MessageDelivered { block_id: Option<String> },
}

/// Tell a waiting one-step Message job's fire how its run ended (delivered, held or failed).
fn finish_job_outcome(tx: &mut Option<tokio::sync::oneshot::Sender<RunOutcome>>, row: &DroneRun, status: RunStatus) {
    let Some(tx) = tx.take() else { return };
    let held = row.block_states.values().any(|b| {
        b.output.as_ref().and_then(|o| o.get("held")).and_then(serde_json::Value::as_bool) == Some(true)
    });
    let block_id = row
        .block_states
        .values()
        .find_map(|b| b.output.as_ref().and_then(|o| o.get("block_id")).and_then(serde_json::Value::as_str))
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    let delivered = status == RunStatus::Done && !held;
    let error = if held {
        "the message was held instead of delivered".to_string()
    } else {
        row.error.clone()
    };
    let _ = tx.send(RunOutcome { delivered, block_id, error });
}

/// Whether a run failed only because its message is held until the agent, which isn't running, starts.
fn waits_for_its_agents_start(error: &str) -> bool {
    error.contains(crate::drone::executor::blocks::message::HELD_MARK) && error.contains("held (not_running)")
}

/// Drain a run's events on a background task; on completion, UPDATE the
/// placeholder row in place and close the run ledger's row.
pub(crate) fn spawn_run_drain(
    state: &AppState,
    mut handle: crate::drone::executor::engine::RunHandle,
    drone_id: String,
    started_at: i64,
    ledger_run: Option<(Arc<crate::backend::jobs::RunLedger>, String)>,
    GraphFacts { reads_vault, spends }: GraphFacts,
    job_outcome: Option<tokio::sync::oneshot::Sender<RunOutcome>>,
) {
    let mstore_for_drain = state.mstore.clone();
    let broker_for_drain = state.broker.clone();
    let state_for_chat = state.clone();
    let run_id_for_drain = handle.run_id.clone();
    let drone_id_for_drain = drone_id;
    let one_step_kind = one_step_kind_of(state, &drone_id_for_drain);
    let one_step_message = one_step_kind.as_deref() == Some("message");
    let one_step_spawn = one_step_kind.as_deref() == Some("spawn");
    tokio::spawn(async move {
        let mut last_status;
        let mut on_row = (RunStatus::Running, String::new());
        let mut output = String::new();
        let mut error = String::new();
        let mut job_outcome = job_outcome;
        while let Some(ev) = handle.events.recv().await {
            // For terminal events, persist the final row
            // BEFORE publishing the event. The frontend
            // subscription path refreshes the runs list on
            // RunDone / RunFailed, and if the publish
            // happens first the refresh sees a stale
            // `running` row (codex P2 on PR #843).
            let is_terminal = matches!(
                ev,
                RunEvent::RunDone { .. } | RunEvent::RunFailed { .. } | RunEvent::RunCancelled { .. }
            );
            if is_terminal {
                match &ev {
                    RunEvent::RunDone { output: o, .. } => {
                        last_status = RunStatus::Done;
                        // Engine already unwraps Response's
                        // `{ "value": ... }` wrapper.
                        output = match o {
                            serde_json::Value::String(s) => s.clone(),
                            other => {
                                serde_json::to_string(other).unwrap_or_default()
                            }
                        };
                    }
                    RunEvent::RunFailed { error: e, .. } => {
                        last_status = RunStatus::Failed;
                        error = e.clone();
                    }
                    RunEvent::RunCancelled { reason, .. } => {
                        last_status = RunStatus::Cancelled;
                        error = reason.clone();
                    }
                    _ => unreachable!(),
                }
                let states = handle.final_states.lock().await.clone();
                let row = DroneRun {
                    id: run_id_for_drain.clone(),
                    drone_id: drone_id_for_drain.clone(),
                    status: last_status.as_str().to_string(),
                    started_at,
                    ended_at: now_ms(),
                    block_states: states,
                    output: output.clone(),
                    error: error.clone(),
                };
                // The Drone run is saved before the job's row closes: whoever
                // sees the job's row ended then finds the run's output.
                match mstore_for_drain.drone_run_update(&row) {
                    Ok(0) => tracing::warn!(
                        run_id = %run_id_for_drain,
                        "drone_run_update: placeholder row missing (race?)"
                    ),
                    Ok(_) => {}
                    Err(e) => tracing::warn!(
                        run_id = %run_id_for_drain,
                        error = %e,
                        "drone_run_update failed"
                    ),
                }
                // A drone that is a member of a chat conversation says there how the run ended. One whose message waits for
                // its agent to start has not: it says so when the message arrives (`job_actions::held_landed`).
                if !(one_step_message && waits_for_its_agents_start(&error)) {
                    crate::server::chat_drones::run_ended(&state_for_chat, &drone_id_for_drain, &run_id_for_drain, last_status, &output, &error, reads_vault);
                }
                close_ledger_run(spends, &ledger_run, &row, last_status, one_step_message, one_step_spawn);
                finish_job_outcome(&mut job_outcome, &row, last_status);
            }
            // A run that needs attention shows it in its row, and shows it is going again when answered.
            note_attention(&mstore_for_drain, (&run_id_for_drain, &drone_id_for_drain, started_at), &ev, &handle.final_states, &mut on_row).await;
            note_question(&state_for_chat, &ledger_run, &drone_id_for_drain, &ev);
            broker_for_drain.publish_event_for::<crate::backend::mps_events::DroneRun>(&run_id_for_drain, &ev, vec![], 0);
        }
    });
}

/// What an agent's own `rundrone` call may start: what the Drone tool's `fire` would start now (a graph the check finds nothing
/// wrong with, a Vault key the agent may use, and a drone of its own that stays inside AgentMux or whose graph the person has let
/// it run). Anything that would ask the person is the Drone tool's `fire`. The person's window is not asked. A drone that
/// does not exist is left for the run to report.
pub(crate) fn run_allowed_for(state: &AppState, ctx: &RpcContext, drone_id: &str) -> Result<(), String> {
    let Actor::Agent(agent) = actor_of(ctx) else { return Ok(()) };
    let Ok(Some(drone)) = state.id_store.drone_get(drone_id) else {
        return Ok(());
    };
    // The uid its approvals are kept under; an agent the srv has no uid for has none, so it asks.
    let uid = state.reactive_handler.get_agent(&agent).and_then(|a| a.uid).unwrap_or_default();
    match crate::server::drone_agent::stand(state, (&uid, &agent), &drone)? {
        crate::server::drone_agent::Stand::Now => Ok(()),
        crate::server::drone_agent::Stand::Asks(_) => Err(format!(
            "FORBIDDEN: an agent can't run {:?} from here: it is not yours, or it reaches outside AgentMux and the person has not let you run it. Use the Drone tool's fire: it asks the person, who has a few seconds to stop it",
            drone.name
        )),
    }
}

/// The most a run's input may hold, as JSON. It lives in the run's memory
/// and the ledger keeps only its hash and size (real-world jobs spec D11).
pub(crate) const MAX_INPUT_BYTES: usize = 64 * 1024;

/// `rundrone`: reads the drone definition from id_store (global), writes the
/// run rows to mstore (per-channel).
pub(crate) async fn start_drone_run(state: &AppState, cmd: RunDroneReq) -> Result<RunResp, String> {
    start_drone_run_as(state, cmd, None).await
}

/// `rundrone` with the run's starter named: `by` is who the ledger row says started it, `None` for the person's
/// window (the operator). The registered handler takes it from the connection.
pub(crate) async fn start_drone_run_as(state: &AppState, cmd: RunDroneReq, by: Option<&str>) -> Result<RunResp, String> {
    let run_id = launch_run(state, &cmd.drone_id, cmd.input.unwrap_or_default(), None, None, by).await?;
    Ok(RunResp { run_id })
}

/// Start a run an agent fires with `Drone` `fire`: the ledger row says which agent did it (`by_agent`
/// is the agent's id), as `agent:<id>` like every other path, so no agent id can read as the operator.
///
/// It runs `drone` as the caller loaded and checked it: the graph is not fetched again, so a drone saved in between is not
/// the one that runs.
pub(crate) async fn start_agent_drone_run(
    state: &AppState,
    drone: &DroneDefinition,
    input: serde_json::Value,
    by_agent: &str,
) -> Result<String, String> {
    let by = Actor::Agent(by_agent.to_string()).label();
    launch_loaded(state, drone.clone(), input, None, None, Some(&by)).await
}

/// Start the run a job's `drone` action asks for. `job_run_id` is the job
/// run's row in the ledger, which runs until the drone does; `run_cap_usd` is
/// the job's per-run cap, which ends the run before its next block once its
/// Agent blocks have spent it. Returns the Drone run's id.
pub(crate) async fn start_job_drone_run(
    state: &AppState,
    drone_id: &str,
    trigger: serde_json::Value,
    (job_run_id, run_cap_usd): (&str, Option<f64>),
) -> Result<JobDroneStart, String> {
    let wf = state
        .id_store
        .drone_get(drone_id)
        .map_err(|e| format!("rundrone: {e}"))?
        .ok_or_else(|| format!("rundrone: drone {drone_id} not found"))?;
    let wait_message = one_step_kind(&wf.graph).as_deref() == Some("message");
    // Read before the launch points the row at its new run.
    let unsent = unsent_try(state, job_run_id);
    let launched = launch_loaded_inner(state, wf, trigger, Some(job_run_id), run_cap_usd, None, wait_message).await?;
    if let Some(run_id) = unsent {
        if let Err(e) = state.mstore.drone_run_delete(&run_id) {
            tracing::warn!(run_id, error = %e, "rundrone: couldn't remove the unsent try before this one");
        }
    }
    match launched.job_outcome {
        Some(rx) => match rx.await {
            Ok(outcome) if outcome.delivered => Ok(JobDroneStart::MessageDelivered { block_id: outcome.block_id }),
            Ok(outcome) => Err(outcome.error),
            Err(_) => Err("the drone run ended without a result".to_string()),
        },
        None => Ok(JobDroneStart::Started),
    }
}

/// The Drone run of the try before this one, when job run `job_run_id` still waits to be sent: it found no agent, and
/// keeping each would leave one more failed run for every try.
fn unsent_try(state: &AppState, job_run_id: &str) -> Option<String> {
    let row = state.cron_scheduler.runs()?.store().job_run_get(job_run_id).ok().flatten()?;
    if row.state != crate::backend::storage::job_runs::state::PENDING {
        return None;
    }
    let before = row.links.get("drone_run_id")?.as_str()?;
    let failed = state.mstore.drone_run_get(before).ok().flatten()?.status == RunStatus::Failed.as_str();
    failed.then(|| before.to_string())
}

/// The graph a run starts on: its hash, and the number of the saved version
/// that has it (the newest, when the definition has not changed since its
/// save). A drone saved before versions existed, or one whose version could not
/// be saved, has number 0; its hash still says which graph the run had.
fn graph_ref_of(state: &AppState, wf: &DroneDefinition) -> GraphRef {
    let hash = graph_hash(&wf.graph);
    let version = match state.id_store.version_resolve(&wf.id, Pin::Latest) {
        Ok(Some(v)) if v.hash == hash => v.version,
        _ => 0,
    };
    GraphRef { version, hash }
}

/// Start a run of `drone_id` with `trigger` as its input. With a
/// `job_run_id` the ledger row is that job run's; without one the run
/// gets a `manual` row of its own, started by `by_agent` when an agent fired it, else the operator.
async fn launch_run(
    state: &AppState,
    drone_id: &str,
    trigger: serde_json::Value,
    job_run_id: Option<&str>,
    run_cap_usd: Option<f64>,
    by_agent: Option<&str>,
) -> Result<String, String> {
    let wf = state
        .id_store
        .drone_get(drone_id)
        .map_err(|e| format!("rundrone: {e}"))?
        .ok_or_else(|| {
            format!("rundrone: drone {drone_id} not found")
        })?;
    launch_loaded(state, wf, trigger, job_run_id, run_cap_usd, by_agent).await
}

/// [`launch_run`] for a drone already loaded: it runs exactly this definition.
async fn launch_loaded(
    state: &AppState,
    wf: DroneDefinition,
    trigger: serde_json::Value,
    job_run_id: Option<&str>,
    run_cap_usd: Option<f64>,
    by_agent: Option<&str>,
) -> Result<String, String> {
    Ok(launch_loaded_inner(state, wf, trigger, job_run_id, run_cap_usd, by_agent, false).await?.run_id)
}

struct Launched {
    run_id: String,
    job_outcome: Option<tokio::sync::oneshot::Receiver<RunOutcome>>,
}

async fn launch_loaded_inner(
    state: &AppState,
    wf: DroneDefinition,
    trigger: serde_json::Value,
    job_run_id: Option<&str>,
    run_cap_usd: Option<f64>,
    by_agent: Option<&str>,
    wait_message: bool,
) -> Result<Launched, String> {
    let size = trigger.to_string().len();
    if size > MAX_INPUT_BYTES {
        return Err(format!("rundrone: the input is {size} bytes; at most {MAX_INPUT_BYTES}"));
    }
    let ledger = state.cron_scheduler.runs().cloned();
    let capacity = ledger.as_ref().map(|l| l.agent_capacity());
    let started_at = now_ms();
    // The run keeps its checkpoints beside its row, and the graph version it started on.
    let persist = Persist { sink: state.mstore.clone(), graph: graph_ref_of(state, &wf) };
    let handle = run_drone_with_capacity(wf.id.clone(), wf.graph.clone(), trigger.clone(), (run_cap_usd, Some(persist)), capacity)
        .await
        .map_err(|e| format!("rundrone: {e}"))?;
    let run_id = handle.run_id.clone();
    let drone_id = wf.id.clone();

    insert_run_placeholder(state, &run_id, &drone_id, started_at)?;

    // The run ledger's row (SPEC_JOBS_AND_TEMPLATES_2026_10_24.md
    // §3.2): the job run's own, or a manual run, linked to this one and
    // closed by the drain.
    let ledger_run = ledger.as_ref().and_then(|l| match job_run_id {
        Some(job_run) => {
            l.drone_attached(job_run, &run_id, &trigger, started_at);
            Some((l.clone(), job_run.to_string()))
        }
        None => {
            let by = by_agent.unwrap_or(crate::backend::jobs::BY_OPERATOR);
            l.drone_started_by(&run_id, &drone_id, &wf.name, started_at, &trigger, by).map(|id| (l.clone(), id))
        }
    });
    let wait_message = wait_message && job_run_id.is_some() && one_step_kind(&wf.graph).as_deref() == Some("message");
    // When the job waits for this message's result, the scheduler records the job row's outcome from it instead of
    // the drain closing the row first; the drain still updates the Drone run.
    let ledger_for_drain = if wait_message { None } else { ledger_run };
    let (outcome_tx, outcome_rx) =
        if wait_message { let (tx, rx) = tokio::sync::oneshot::channel(); (Some(tx), Some(rx)) } else { (None, None) };

    // Read from the graph this run starts on: a Vault entry limits where its text is shown, a step that spends its cost.
    let facts = GraphFacts::of(state, &wf.graph);
    spawn_run_drain(state, handle, drone_id, started_at, ledger_for_drain, facts, outcome_tx);

    Ok(Launched { run_id, job_outcome: outcome_rx })
}

/// What `resolvedronerun` is asked to do with a run that needs attention.
#[derive(Debug, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct ResolveRunReq {
    pub run_id: String,
    /// `run_again` (the step may repeat what it did before the restart), `skip`
    /// (carry on as if it had finished with `output`) or `cancel` (end the run).
    pub action: String,
    /// With `run_again` and `skip`: the step being answered. Refused when another step is the one waiting.
    #[serde(default)]
    pub block_id: String,
    /// With `skip`: what the step is taken to have said. It is treated as
    /// outside text (tainted) whoever sends it. At most 64 KB.
    #[serde(default)]
    #[ts(type = "unknown", optional)]
    pub output: Option<serde_json::Value>,
}

#[derive(Debug, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct ResolveRunResp {
    pub run_id: String,
    pub action: String,
}

/// The answer to a step that waits for the person, as `resolvedronerun` takes it: from the person's proven
/// window only. An agent's call, and a connection that has proved nothing, is refused whatever it carries,
/// including the output a `skip` would give the step.
pub(crate) fn resolve_drone_run_as(ctx: &RpcContext, cmd: ResolveRunReq) -> Result<ResolveRunResp, String> {
    ctx.operator_only("only the person answers a run that needs attention: ask the person (a run that waits is shown in the Drone pane and Runs)")?;
    resolve_drone_run(cmd)
}

/// `resolvedronerun`: answer a run that is waiting, `needs_attention`, for what to
/// do with the step that was running when AgentMux stopped.
pub(crate) fn resolve_drone_run(cmd: ResolveRunReq) -> Result<ResolveRunResp, String> {
    let ResolveRunReq { run_id, action, block_id, output } = cmd;
    if !drone_decision::is_waiting(&run_id) {
        return Err(format!("resolvedronerun: run {run_id} is not waiting for an answer"));
    }
    match action.as_str() {
        "run_again" => drone_decision::decide(&run_id, &block_id, Decision::RunAgain),
        "skip" => {
            let output = output.ok_or("resolvedronerun: `skip` needs `output`, what the step is taken to have said")?;
            let size = output.to_string().len();
            if size > MAX_INPUT_BYTES {
                return Err(format!("resolvedronerun: the output is {size} bytes; at most {MAX_INPUT_BYTES}"));
            }
            drone_decision::decide(&run_id, &block_id, Decision::Skip { output })
        }
        "cancel" => crate::backend::drone_cancel::cancel_run(&run_id, "cancelled when asked what to do with a step that needed attention")
            .then_some(())
            .ok_or_else(|| format!("run {run_id} is not running")),
        other => Err(format!("resolvedronerun: unknown action {other:?}; use run_again, skip or cancel")),
    }
    .map_err(|e| if e.starts_with("resolvedronerun") { e } else { format!("resolvedronerun: {e}") })?;
    Ok(ResolveRunResp { run_id, action })
}

/// What `resumedronewait` brings to a run waiting on an event.
#[derive(Debug, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct ResumeWaitReq {
    /// The key the run's `Waiting` event gave. Whoever holds it can end the wait, once.
    pub key: String,
    /// What the event says, at most 64 KB. The run reads it as outside text (tainted).
    #[serde(default)]
    #[ts(type = "unknown", optional)]
    pub payload: Option<serde_json::Value>,
}

#[derive(Debug, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct ResumeWaitResp {
    pub resumed: bool,
}

/// `resumedronewait`: end a Wait block that waits on an event.
#[cfg(test)]
pub(crate) fn resume_drone_wait(cmd: ResumeWaitReq) -> Result<ResumeWaitResp, String> {
    resume_drone_wait_as(cmd, crate::backend::jobs::BY_OPERATOR)
}

/// `resumedronewait` with the caller named as the connection says (the log line names it): the key is what
/// guards a Wait block's wait. An Approval's wait is not ended here (`drone_wait::open_for_person`).
pub(crate) fn resume_drone_wait_as(cmd: ResumeWaitReq, by: &str) -> Result<ResumeWaitResp, String> {
    tracing::info!(by = %by, "resumedronewait: a wait is being ended");
    let payload = cmd.payload.unwrap_or(serde_json::Value::Null);
    let size = payload.to_string().len();
    if size > MAX_INPUT_BYTES {
        return Err(format!("resumedronewait: the payload is {size} bytes; at most {MAX_INPUT_BYTES}"));
    }
    crate::backend::drone_wait::signal(&cmd.key, payload).map_err(|e| format!("resumedronewait: {e}"))?;
    Ok(ResumeWaitResp { resumed: true })
}

/// `listdroneruns`.
pub(crate) fn list_drone_runs(state: &AppState, cmd: ListRunsReq) -> Result<Vec<DroneRun>, String> {
    let limit = cmd.limit.clamp(0, MAX_LIST_LIMIT);
    let list = state
        .mstore
        .drone_runs_for(&cmd.drone_id, limit)
        .map_err(|e| format!("listdroneruns: {e}"))?;
    Ok(list)
}

/// `getdronerun`: one trace row by id, regardless of how many newer runs the drone has.
pub(crate) fn get_drone_run(state: &AppState, cmd: GetDroneRunReq) -> Result<Option<DroneRun>, String> {
    if cmd.run_id.trim().is_empty() {
        return Err("getdronerun: run_id is required".to_string());
    }
    state
        .mstore
        .drone_run_get(&cmd.run_id)
        .map_err(|e| format!("getdronerun: {e}"))
}

pub fn register_drone_handlers(engine: &Arc<WshRpcEngine>, state: &AppState) {
    let s = state.clone();
    engine.register_typed(
        COMMAND_LIST_DRONES,
        // `Option<_>` -- see `ListDronesReq`: it is what makes both encodings
        // of "no argument" deserialize.
        move |_req: Option<ListDronesReq>, _ctx| {
            let s = s.clone();
            async move { list_drones(&s) }
        },
    );

    let s = state.clone();
    engine.register_typed(COMMAND_LIST_DRONE_CARDS, move |_req: Option<ListDronesReq>, _ctx| {
        let s = s.clone();
        async move { list_drone_cards(&s) }
    });

    let s = state.clone();
    engine.register_typed(COMMAND_GET_DRONE_STATE, move |cmd: GetDroneReq, _ctx| {
        let s = s.clone();
        async move { get_drone_state(&s, cmd) }
    });

    let s = state.clone();
    engine.register_typed(COMMAND_GET_DRONE, move |cmd: GetDroneReq, _ctx| {
        let s = s.clone();
        async move { get_drone(&s, cmd) }
    });

    let s = state.clone();
    engine.register_typed(COMMAND_UPSERT_DRONE, move |cmd: DroneDefinition, ctx| {
        let s = s.clone();
        async move { upsert_drone_from_client(&s, cmd, &recorded_as(&ctx)) }
    });

    let s = state.clone();
    engine.register_typed(COMMAND_DELETE_DRONE, move |cmd: DeleteDroneReq, ctx| {
        let s = s.clone();
        async move { delete_drone_as(&s, cmd, &recorded_as(&ctx)) }
    });

    let s = state.clone();
    engine.register_typed(COMMAND_RUN_DRONE, move |cmd: RunDroneReq, ctx| {
        let s = s.clone();
        async move {
            run_allowed_for(&s, &ctx, &cmd.drone_id)?;
            let by = run_started_by(&ctx);
            start_drone_run_as(&s, cmd, by.as_deref()).await
        }
    });

    engine.register_typed(COMMAND_RESOLVE_DRONE_RUN, move |cmd: ResolveRunReq, ctx| async move { resolve_drone_run_as(&ctx, cmd) });
    engine.register_typed(COMMAND_RESUME_DRONE_WAIT, move |cmd: ResumeWaitReq, ctx| async move { resume_drone_wait_as(cmd, &recorded_as(&ctx)) });
    let s = state.clone();
    engine.register_typed(COMMAND_REPLAY_DRONE_RUN, move |cmd: crate::server::drone_replay::ReplayRunReq, ctx| {
        let s = s.clone();
        async move {
            let by = run_started_by(&ctx);
            crate::server::drone_replay::replay_drone_run_as(&s, cmd, by.as_deref()).await
        }
    });

    let s = state.clone();
    engine.register_typed(COMMAND_GET_DRONE_PAYLOAD_SCHEMA, move |cmd: crate::server::drone_payload::PayloadSchemaReq, _ctx| {
        let s = s.clone();
        async move { crate::server::drone_payload::get_payload_schema(&s, cmd) }
    });

    crate::server::drone_approval_handlers::register(engine, state);
    crate::server::drone_access_handlers::register(engine, state);

    let s = state.clone();
    engine.register_typed(COMMAND_LIST_DRONE_RUNS, move |cmd: ListRunsReq, _ctx| {
        let s = s.clone();
        async move { list_drone_runs(&s, cmd) }
    });

    let s = state.clone();
    engine.register_typed(COMMAND_GET_DRONE_RUN, move |cmd: GetDroneRunReq, _ctx| {
        let s = s.clone();
        async move { get_drone_run(&s, cmd) }
    });
}

use agentmux_common::time::now_ms;

#[cfg(test)]
mod tests {
    use super::*;

    fn a_step(status: &str) -> crate::drone::types::BlockState {
        crate::drone::types::BlockState { status: status.to_string(), output: None, error: None, started_at: Some(1), completed_at: None }
    }

    /// A run still going shows the steps it has got through: the saved row follows each step that starts or ends, and keeps
    /// the status it had (a run at a wait stays waiting while another step of it ends), so `Drone run` is not a stale snapshot.
    #[tokio::test]
    async fn a_run_that_is_still_going_has_its_steps_in_its_row() {
        let state = crate::server::tests::test_state();
        let def: DroneDefinition = serde_json::from_value(serde_json::json!({ "id": "", "name": "Two steps", "created_at": 0, "updated_at": 0 })).unwrap();
        let drone = upsert_drone(&state, def).unwrap();
        insert_run_placeholder(&state, "run-live", &drone.id, 1).unwrap();
        assert!(state.mstore.drone_run_get("run-live").unwrap().unwrap().block_states.is_empty(), "nothing yet");

        let states = tokio::sync::Mutex::new(HashMap::from([("first".to_string(), a_step("done")), ("second".to_string(), a_step("running"))]));
        let ids = ("run-live", drone.id.as_str(), 1);
        let mut on_row = (RunStatus::Running, String::new());
        let started = RunEvent::BlockStarted { run_id: "run-live".into(), block_id: "second".into() };
        note_attention(&state.mstore, ids, &started, &states, &mut on_row).await;
        let row = state.mstore.drone_run_get("run-live").unwrap().unwrap();
        assert_eq!(row.status, "running");
        assert_eq!(row.block_states["first"].status, "done", "the step that ended is in the row");
        assert_eq!(row.block_states["second"].status, "running", "and the one that is going");

        // A step ends while the run waits: the row still says waiting, and has the step.
        let waiting = RunEvent::Waiting { run_id: "run-live".into(), block_id: "second".into(), resume_at: None, on: None, key: None };
        note_attention(&state.mstore, ids, &waiting, &states, &mut on_row).await;
        states.lock().await.insert("third".to_string(), a_step("done"));
        let done = RunEvent::BlockDone { run_id: "run-live".into(), block_id: "third".into(), output: serde_json::Value::Null };
        note_attention(&state.mstore, ids, &done, &states, &mut on_row).await;
        let row = state.mstore.drone_run_get("run-live").unwrap().unwrap();
        assert_eq!(row.status, "waiting");
        assert_eq!(row.block_states.len(), 3);
        assert_eq!(row.ended_at, 0, "it has not ended");
    }

    /// A block's state is in the states before its event is sent, so the drain, which reads them when the event arrives,
    /// finds the step the event is about.
    #[tokio::test]
    async fn a_blocks_state_is_kept_before_its_event_reaches_the_drain() {
        use crate::drone::types::{DroneGraph, FlowEdge, FlowNode, NodePosition};
        let node = |id: &str, data: serde_json::Value| FlowNode { id: id.to_string(), position: NodePosition::default(), data, node_type: None };
        let graph = DroneGraph {
            nodes: vec![
                node("start", serde_json::json!({ "kind": "variables", "entries": [{ "name": "n", "value": "x" }] })),
                node("done", serde_json::json!({ "kind": "response", "template": "{{var.n}}!" })),
            ],
            edges: vec![FlowEdge { id: "e1".into(), source: "start".into(), target: "done".into(), source_handle: None, target_handle: None }],
        };
        let mut handle = crate::drone::executor::run_drone("d".into(), graph, serde_json::Value::Null, (None, None)).await.unwrap();
        let mut checked = 0;
        while let Some(ev) = handle.events.recv().await {
            // The run goes on while this reads, so a started block may already be done: it has to be there, and a block
            // that is reported done has to say so.
            let (block, done) = match &ev {
                RunEvent::BlockStarted { block_id, .. } => (block_id, false),
                RunEvent::BlockDone { block_id, .. } => (block_id, true),
                _ => continue,
            };
            let got = handle.final_states.lock().await.get(block).map(|s| s.status.clone());
            assert!(got.is_some(), "{block} has no state when its event arrived");
            assert!(!done || got.as_deref() == Some("done"), "{block} is {got:?} when its done event arrived");
            checked += 1;
        }
        assert!(checked >= 4, "both blocks started and ended: {checked}");
    }

    /// Every drone command records its request and response type, which is the
    /// property the generated bindings are derived from — a command that
    /// silently falls back to `register_handler` disappears from here rather
    /// than being recorded wrong, and that absence is what this catches.
    // `tokio::test`, not `test`: `test_state()` builds the fs-watch pool,
    // which spawns, so it needs a runtime.
    #[tokio::test]
    async fn register_typed_records_every_drone_command() {
        let (engine, _rx) = WshRpcEngine::new();
        let state = crate::server::tests::test_state();
        register_drone_handlers(&engine, &state);
        let schema = engine.schema_json();
        let rows = schema.as_array().unwrap();
        let find = |cmd: &str| {
            rows.iter()
                .find(|r| r["command"] == cmd)
                .unwrap_or_else(|| panic!("{cmd} missing from the schema — did it fall back to register_handler?"))
        };

        for (cmd, req, resp) in [
            (COMMAND_GET_DRONE, "GetDroneReq", "DroneDefinition"),
            (COMMAND_GET_DRONE_RUN, "GetDroneRunReq", "DroneRun"),
            (COMMAND_GET_DRONE_STATE, "GetDroneReq", "DroneStateInfo"),
            (COMMAND_UPSERT_DRONE, "DroneDefinition", "DroneDefinition"),
            (COMMAND_DELETE_DRONE, "DeleteDroneReq", "DeleteResp"),
            (COMMAND_RUN_DRONE, "RunDroneReq", "RunResp"),
            (COMMAND_RESOLVE_DRONE_RUN, "ResolveRunReq", "ResolveRunResp"),
            (COMMAND_RESUME_DRONE_WAIT, "ResumeWaitReq", "ResumeWaitResp"),
            (COMMAND_REPLAY_DRONE_RUN, "ReplayRunReq", "ReplayRunResp"),
            (crate::backend::rpc_types::COMMAND_GET_DRONE_ACCESS, "GetDroneAccessReq", "DroneAccess"),
            (crate::backend::rpc_types::COMMAND_SET_DRONE_AGENTS, "SetDroneAgentsReq", "DroneAccess"),
        ] {
            let row = find(cmd);
            assert_eq!(row["requestName"], req, "{cmd} request");
            assert!(
                row["responseName"].as_str().unwrap().contains(resp),
                "{cmd} response should mention {resp}, got {:?}",
                row["responseName"],
            );
        }

        // The two list commands answer `Vec<_>`, whose recorded name keeps its
        // full path (truncating at the last `::` would yield `DroneRun>`).
        for (cmd, elem) in [
            (COMMAND_LIST_DRONES, "DroneDefinition"),
            (COMMAND_LIST_DRONE_CARDS, "DroneCardInfo"),
            (COMMAND_LIST_DRONE_RUNS, "DroneRun"),
        ] {
            let got = find(cmd)["responseName"].as_str().unwrap().to_string();
            assert!(
                got.starts_with("alloc::vec::Vec<") && got.contains(elem),
                "{cmd} should answer Vec<{elem}>, got {got:?}",
            );
        }
    }

    /// `listdrones` takes no argument, and the two encodings of that both
    /// reach the server: the stub sends `{}`, a client that omits `data`
    /// sends `null`. A bare struct rejects the second, a `()` rejects the
    /// first — `Option<ListDronesReq>` is what takes both.
    #[test]
    fn listdrones_request_accepts_both_encodings_of_no_argument() {
        for payload in [serde_json::json!({}), serde_json::Value::Null] {
            serde_json::from_value::<Option<ListDronesReq>>(payload.clone())
                .unwrap_or_else(|e| panic!("{payload} should deserialize, got {e}"));
        }
        // ...and the bare struct really does reject null, so the Option is
        // load-bearing rather than decoration.
        assert!(serde_json::from_value::<ListDronesReq>(serde_json::Value::Null).is_err());
    }

    /// `limit` is `serde(default)`, which ts-rs cannot express on a non-Option
    /// field — the stub's `ListDroneRunsInput` restores the optionality by
    /// deriving from the generated type. Pin the server half: drop the default
    /// and that derived TS type becomes a lie.
    #[test]
    fn listruns_request_accepts_a_missing_limit() {
        let req: ListRunsReq =
            serde_json::from_value(serde_json::json!({ "drone_id": "d1" }))
                .expect("limit is serde(default) and may be omitted");
        assert_eq!(req.drone_id, "d1");
        assert_eq!(req.limit, default_limit(), "an omitted limit falls back to the default");
    }

    fn drone_named(name: &str) -> DroneDefinition {
        serde_json::from_value(serde_json::json!({ "id": "", "name": name, "created_at": 0, "updated_at": 0 })).unwrap()
    }

    fn run_row(id: &str, drone_id: &str, started_at: i64) -> DroneRun {
        DroneRun {
            id: id.to_string(),
            drone_id: drone_id.to_string(),
            status: RunStatus::Done.as_str().to_string(),
            started_at,
            ended_at: started_at + 1,
            block_states: HashMap::new(),
            output: String::new(),
            error: String::new(),
        }
    }

    /// The handlers run without the engine: an upsert mints an id and stamps
    /// both times, and `get` and `list` then agree with it.
    #[tokio::test]
    async fn upsert_get_and_list_drones_agree() {
        let state = crate::server::tests::test_state();
        let saved = upsert_drone(&state, drone_named("nightly")).unwrap();
        assert!(!saved.id.is_empty(), "a new drone gets an id");
        assert!(saved.created_at > 0 && saved.updated_at >= saved.created_at);

        let got = get_drone(&state, GetDroneReq { id: saved.id.clone() }).unwrap().expect("saved drone is found");
        assert_eq!(got.name, "nightly");
        assert!(list_drones(&state).unwrap().iter().any(|d| d.id == saved.id));
        assert!(get_drone(&state, GetDroneReq { id: "nope".into() }).unwrap().is_none());
    }

    /// A save says when the drone it was made from was last saved: over a newer save, or a deleted drone, nothing is written.
    #[tokio::test]
    async fn a_clients_save_of_a_drone_saved_since_or_deleted_writes_nothing() {
        let state = crate::server::tests::test_state();
        let saved = upsert_drone_from_client(&state, drone_named("open in a window"), "operator").unwrap();
        let older = DroneDefinition { name: "from a stale window".into(), updated_at: saved.updated_at - 1, ..saved.clone() };
        let err = upsert_drone_from_client(&state, older.clone(), "operator").unwrap_err();
        assert!(err.contains("drone-changed:"), "{err}");
        let got = get_drone(&state, GetDroneReq { id: saved.id.clone() }).unwrap().unwrap();
        assert_eq!(got.name, "open in a window");
        // Made from the current one, it is saved.
        upsert_drone_from_client(&state, DroneDefinition { name: "renamed".into(), ..got }, "operator").unwrap();

        delete_drone(&state, DeleteDroneReq { id: saved.id.clone() }).unwrap();
        let err = upsert_drone_from_client(&state, older, "operator").unwrap_err();
        assert!(err.contains("drone-deleted:"), "{err}");
        assert!(list_drones(&state).unwrap().is_empty(), "it did not come back");
    }

    /// A `created_at` the caller sends is kept; only a zero one is stamped.
    #[tokio::test]
    async fn upsert_drone_keeps_a_created_time_the_caller_sends() {
        let state = crate::server::tests::test_state();
        let mut first = drone_named("keeps-created");
        first.created_at = 1_000;
        let saved = upsert_drone(&state, first).unwrap();
        assert_eq!(saved.created_at, 1_000);
        assert!(saved.updated_at > 1_000);
    }

    /// Deleting a drone keeps its recorded runs in Runs (the drone is marked gone there), and a second delete reports
    /// false rather than erroring.
    #[tokio::test]
    async fn delete_drone_keeps_its_runs_and_reports_whether_it_existed() {
        let state = crate::server::tests::test_state();
        let saved = upsert_drone(&state, drone_named("doomed")).unwrap();
        state.mstore.drone_run_insert(&run_row("run-doomed", &saved.id, 5)).unwrap();

        assert!(delete_drone(&state, DeleteDroneReq { id: saved.id.clone() }).unwrap().deleted);
        assert!(get_drone(&state, GetDroneReq { id: saved.id.clone() }).unwrap().is_none());
        assert_eq!(state.mstore.drone_runs_for(&saved.id, 10).unwrap().len(), 1, "the run history stays in Runs");
        assert!(!delete_drone(&state, DeleteDroneReq { id: saved.id }).unwrap().deleted);
    }

    /// A trace row older than the newest 200 runs is still found by id, the lookup the Runs detail uses.
    #[tokio::test]
    async fn get_drone_run_finds_a_run_beyond_the_newest_page() {
        let state = crate::server::tests::test_state();
        state.mstore.drone_run_insert(&run_row("old-run", "d-old", 1)).unwrap();
        for i in 2..=250 {
            state.mstore.drone_run_insert(&run_row(&format!("new-{i}"), "d-old", i)).unwrap();
        }
        let newest = list_drone_runs(&state, ListRunsReq { drone_id: "d-old".into(), limit: 200 }).unwrap();
        assert_eq!(newest.len(), 200);
        assert!(newest.iter().all(|r| r.id != "old-run"), "the old run is outside the newest 200");
        let got = get_drone_run(&state, GetDroneRunReq { run_id: "old-run".into() }).unwrap().unwrap();
        assert_eq!(got.id, "old-run");
        assert!(get_drone_run(&state, GetDroneRunReq { run_id: "missing".into() }).unwrap().is_none());
        assert!(get_drone_run(&state, GetDroneRunReq { run_id: "  ".into() }).is_err());
    }

    /// `limit` is clamped into 0..=MAX_LIST_LIMIT rather than trusted.
    #[tokio::test]
    async fn list_drone_runs_clamps_the_limit() {
        let state = crate::server::tests::test_state();
        for (i, id) in ["r1", "r2", "r3"].iter().enumerate() {
            state.mstore.drone_run_insert(&run_row(id, "clamp-drone", i as i64)).unwrap();
        }
        let list = |limit: i64| list_drone_runs(&state, ListRunsReq { drone_id: "clamp-drone".into(), limit }).unwrap();
        assert_eq!(list(2).len(), 2);
        assert_eq!(list(-5).len(), 0, "a negative limit is clamped to none, not an error");
        assert_eq!(list(i64::MAX).len(), 3, "a huge limit is capped, and still returns what exists");
    }

    /// The record names the connection's own identity: the person's window is `operator`, an agent is `agent:<id>`
    /// (and no agent id can read as `operator`), and a connection that has proved nothing is not the operator.
    #[test]
    fn a_call_is_recorded_as_its_connection_and_never_as_what_it_claims() {
        let agent = RpcContext { agent_id: "opaz".into(), ..Default::default() };
        let named_operator = RpcContext { agent_id: "operator".into(), operator_proven: true, ..Default::default() };
        let person = RpcContext { operator_proven: true, operator_person: Some("p1".into()), ..Default::default() };
        assert_eq!(recorded_as(&RpcContext::operator_for_tests()), "operator");
        assert_eq!(recorded_as(&person), "operator", "a person's window is the operator");
        assert_eq!(recorded_as(&agent), "agent:opaz");
        assert_eq!(recorded_as(&named_operator), "agent:operator", "an agent called operator is still an agent, proof flag or not");
        assert_eq!(recorded_as(&RpcContext::default()), "unproven");
        assert_eq!(run_started_by(&RpcContext::operator_for_tests()), None, "the window is the ledger's default, the operator");
        assert_eq!(run_started_by(&agent).as_deref(), Some("agent:opaz"));
        assert_eq!(run_started_by(&named_operator).as_deref(), Some("agent:operator"));
        assert_eq!(run_started_by(&RpcContext::default()).as_deref(), Some("unproven"));
    }

    #[tokio::test]
    async fn a_trigger_saved_in_a_persons_window_is_the_operators() {
        use crate::backend::storage::drone_types::DroneTrigger;
        let mut state = crate::server::tests::test_state();
        crate::server::cron::use_test_store_for_jobs(&mut state);
        let person = RpcContext { operator_proven: true, operator_person: Some("p1".into()), ..Default::default() };
        let mut drone = drone_named("web trigger");
        drone.triggers = Some(vec![DroneTrigger {
            id: "t-web".into(),
            name: "morning".into(),
            kind: "every".into(),
            seconds: Some(900),
            enabled: true,
            ..Default::default()
        }]);
        upsert_drone_as(&state, drone, &recorded_as(&person)).unwrap();
        let job = state.mstore.cron_get("t-web").unwrap().expect("the trigger's scheduler row");
        assert_eq!((job.created_by.as_str(), job.created_by_uid.as_str()), ("operator", ""));
        assert!(crate::server::job_actions::operator_made(&job));
    }

    /// A drone an agent saves has a version that says so, and one the window saves says `operator`.
    #[tokio::test]
    async fn a_drone_an_agent_saves_is_shown_as_that_agents() {
        let state = crate::server::tests::test_state();
        let agent = RpcContext { agent_id: "opaz".into(), ..Default::default() };
        let by_agent = upsert_drone_as(&state, drone_named("agents drone"), &recorded_as(&agent)).unwrap();
        let by_window = upsert_drone_as(&state, drone_named("windows drone"), &recorded_as(&RpcContext::operator_for_tests())).unwrap();
        let saved_by = |id: &str| state.id_store.version_resolve(id, Pin::Latest).unwrap().expect("a version").saved_by;
        assert_eq!(saved_by(&by_agent.id), "agent:opaz");
        assert_eq!(saved_by(&by_window.id), "operator");
        // A save with no caller behind it (a template the person installed) is the operator's, as before.
        let plain = upsert_drone(&state, drone_named("installed")).unwrap();
        assert_eq!(saved_by(&plain.id), "operator");
    }

    /// The agent that makes a drone owns it; a person's drone has no owner; a later save, by anyone, leaves the
    /// owner as it was; deleting the drone forgets it.
    #[tokio::test]
    async fn an_agent_that_makes_a_drone_owns_it_and_a_later_save_changes_nothing() {
        let state = crate::server::tests::test_state();
        let owner_of = |id: &str| state.id_store.access_get(id).unwrap().owner;
        let opaz = RpcContext { agent_id: "Opaz".into(), ..Default::default() };
        let korp = RpcContext { agent_id: "korp".into(), ..Default::default() };
        let made = upsert_drone_as(&state, drone_named("opaz's"), &recorded_as(&opaz)).unwrap();
        assert_eq!(owner_of(&made.id), "opaz", "kept in lower case");
        let mut renamed = made.clone();
        renamed.name = "renamed by korp".into();
        upsert_drone_as(&state, renamed, &recorded_as(&korp)).unwrap();
        assert_eq!(owner_of(&made.id), "opaz", "another agent's edit does not take the drone");
        let by_window = upsert_drone_as(&state, drone_named("the person's"), &recorded_as(&RpcContext::operator_for_tests())).unwrap();
        assert_eq!(owner_of(&by_window.id), "", "a person's drone has no owner");
        let mut taken = by_window.clone();
        taken.name = "an agent edits it".into();
        upsert_drone_as(&state, taken, &recorded_as(&opaz)).unwrap();
        assert_eq!(owner_of(&by_window.id), "", "editing a person's drone does not make it the agent's");
        delete_drone_as(&state, DeleteDroneReq { id: made.id.clone() }, "operator").unwrap();
        assert_eq!(state.id_store.access_get(&made.id).unwrap(), crate::drone::access::DroneAccess::default());
    }

    #[tokio::test]
    async fn start_drone_run_of_an_unknown_drone_is_an_error() {
        let state = crate::server::tests::test_state();
        let err = start_drone_run(&state, RunDroneReq { drone_id: "ghost".into(), input: None }).await.unwrap_err();
        assert_eq!(err, "rundrone: drone ghost not found");
    }

    /// A run leaves its row behind before the call returns, so the pane's
    /// refresh right after sees it.
    #[tokio::test]
    async fn start_drone_run_leaves_a_run_row_before_it_returns() {
        let state = crate::server::tests::test_state();
        let saved = upsert_drone(&state, drone_named("runs")).unwrap();
        let resp = start_drone_run(&state, RunDroneReq { drone_id: saved.id.clone(), input: None }).await.unwrap();
        let runs = state.mstore.drone_runs_for(&saved.id, 10).unwrap();
        assert!(runs.iter().any(|r| r.id == resp.run_id), "the run row exists: {runs:?}");
    }
}
