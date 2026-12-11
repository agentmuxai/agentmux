// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! `drone.fire`: a pinned peer asks this machine to fire one of its drones (the Drone spec's `peer_event`, section 3.3).
//!
//! A peer's signature proves who asked, not that the payload is clean, so the run is started by the code an agent's
//! `Drone fire` uses here, with the peer as the agent: `slug@machine`, which no local agent's name can equal. That agent
//! owns no drone and was given none, so the drone's owner is asked first (the same card and countdown as for a local agent
//! that fires a drone that is not its own), and the check, the Vault rules and the caps apply on this machine as they do
//! to a local fire. Nothing the peer sends turns a drone on, and a drone this machine has not allowed to run does not run.
//!
//! The payload is outside text, as every trigger's is: the run reads it as `{{trigger.payload.*}}`, with the framing
//! `trigger.kind` (`peer_event`), `trigger.from` (the asking agent) and `trigger.machine`, which this machine sets from
//! the verified caller, so a payload cannot claim to be someone else.

use serde_json::{json, Value};

use super::{AppState, RemoteCaller, RemoteRefusal, RemoteResult};
use crate::drone::storage::DroneStore;
use crate::server::drone_agent;

/// A drone-agent error (`CODE: text`) as the refusal a peer reads.
fn refused(message: String) -> RemoteRefusal {
    let code = match message.split(':').next() {
        Some("INVALID_ARG") => "invalid_arg",
        Some("FORBIDDEN") => "forbidden",
        Some("NOT_FOUND") => "not_found",
        Some("LIMIT") => "limit",
        _ => "failed",
    };
    RemoteRefusal::new(code, message)
}

/// `{ drone_id, input? }`: the drone by id or exact name, and the payload (a JSON object, at most 64 KB).
pub(super) async fn fire(state: &AppState, caller: &RemoteCaller, params: Value) -> RemoteResult {
    let actor = caller.actor();
    let uid = format!("{}{}", crate::backend::sensitive_requests::REMOTE_OWNER_PREFIX, actor);
    let payload = drone_agent::input_of(&params).map_err(refused)?;
    let body = json!({
        "drone_id": params.get("drone_id").cloned().unwrap_or(Value::Null),
        "input": { "kind": "peer_event", "from": actor, "machine": caller.machine, "payload": payload },
    });
    drone_agent::fire(state, (&uid, &actor), &body).await.map_err(refused)
}

/// `{ run_id }`: where a run this machine started for a peer stands: `status`, `started_at` and `ended_at` (0 while it goes on).
/// No output and no error text: those can hold what a Vault credential fetched, and the run id is only what a peer was given.
pub(super) async fn run_status(state: &AppState, _caller: &RemoteCaller, params: Value) -> RemoteResult {
    let id = params.get("run_id").and_then(Value::as_str).map(str::trim).unwrap_or_default();
    if id.is_empty() {
        return Err(RemoteRefusal::new("invalid_arg", "run_id is required"));
    }
    match state.mstore.drone_run_get(id) {
        Ok(Some(run)) => Ok(json!({ "run_id": run.id, "status": run.status, "started_at": run.started_at, "ended_at": run.ended_at })),
        Ok(None) => Err(RemoteRefusal::new("not_found", "no such run")),
        Err(e) => Err(RemoteRefusal::failed(format!("drone run: {e}"))),
    }
}

#[cfg(test)]
#[path = "drone_ops_tests.rs"]
mod tests;
