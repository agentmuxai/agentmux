// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! A drone job that runs on another machine (`run_on`, the Drone spec's section 3.3).
//!
//! The job's drone is named, not shipped: the other machine runs *its own* drone of that name, so a peer never makes a
//! machine run a graph it does not hold. The start is the same operation a peer's `Drone fire` makes (`drone.fire`), signed by the
//! agent that owns the job, so the other machine's owner is asked first unless the drone was given to that agent there. The job's
//! row here stays running, linked to the remote run (`links.run_on`), and a follower reads the run's status every
//! [`POLL`] and closes the row when the run has ended, or `target_gone` when the machine stops answering.
//!
//! A machine that matches nothing (no such name, no peer with that label), or has no drone of that name, ends the run
//! `target_missing`.

use std::time::Duration;

use serde_json::{json, Value};

use crate::backend::cron::ActionOutcome;
use crate::backend::jobs::definition::RunOn;
use crate::backend::lan::discovery::LanInstance;
use crate::backend::storage::cron::CronJob;
use crate::backend::storage::job_runs::{infra, reason};
use crate::server::remote_ops::op::{OpStatus, RemoteOpResult};
use crate::server::remote_ops::send;

use crate::drone::storage::DroneStore;

use super::AppState;

/// How often the remote run's status is read.
const POLL: Duration = Duration::from_secs(15);
/// Reads in a row that may fail before the machine counts as gone.
const GONE_AFTER: u32 = 8;
/// The longest a followed run is waited for: a day.
const GIVE_UP: Duration = Duration::from_secs(24 * 60 * 60);

/// The peer `run_on` names: by name, or the first by name with the operating system a label says.
pub(crate) fn target_of(peers: &[LanInstance], run_on: &RunOn) -> Result<LanInstance, String> {
    let (host, label) = (run_on.host.trim(), run_on.label.trim());
    if !host.is_empty() {
        return send::resolve_peer(peers, host);
    }
    let Some(("os", os)) = label.split_once(':') else {
        return Err(format!("only os:<name> labels are known here, not {label:?}"));
    };
    let mut named: Vec<&LanInstance> = peers.iter().filter(|p| p.os.trim().eq_ignore_ascii_case(os.trim())).collect();
    named.sort_by_key(|p| p.hostname.to_ascii_lowercase());
    named.first().map(|p| (*p).clone()).ok_or_else(|| format!("no LAN peer runs {}", os.trim()))
}

/// What the remote run's status says about the job's row: `Some((ok, summary))` once the run has ended, `None` while it goes on.
pub(crate) fn closing(host: &str, status: &Value) -> Option<(bool, String)> {
    let ended = status.get("ended_at").and_then(Value::as_i64).unwrap_or(0) > 0;
    if !ended {
        return None;
    }
    let s = status.get("status").and_then(Value::as_str).unwrap_or("ended");
    Some((s == "done", format!("the run on {host} ended {s}")))
}

/// Start the job's drone on the machine `run_on` names. The job's row is `run_id`.
pub(crate) async fn start(state: &AppState, job: &CronJob, run_id: &str, drone_id: &str, run_on: &RunOn, trigger: Value) -> ActionOutcome {
    let peers = state.lan_discovery.get_instances();
    let peer = match target_of(&peers, run_on) {
        Ok(p) => p,
        Err(e) => return ActionOutcome::TargetMissing(e),
    };
    let host = send::host_for(&peer, &peers);
    let name = match state.id_store.drone_get(drone_id) {
        Ok(Some(d)) => d.name,
        _ => return ActionOutcome::Failed(format!("the drone {drone_id} is not here, so there is no name to run on {host}")),
    };
    let owner = job.owner_uid().to_string();
    let slug = match state.mstore.agent_def_get(&owner) {
        Ok(Some(def)) if !def.slug.is_empty() => def.slug,
        _ => return ActionOutcome::Failed("the job's owner is not an agent here, so nothing can sign the request to the other machine".to_string()),
    };
    let why = format!("job {} runs the drone {name}", job.name);
    let answer = send::call(state, &slug, &host, "drone.fire", json!({ "drone_id": name, "input": trigger }), &why).await;
    let remote_run = match started(&host, &answer) {
        Ok(id) => id,
        Err(e) if e.starts_with(reason::TARGET_MISSING) => return ActionOutcome::TargetMissing(e),
        Err(e) => return ActionOutcome::Failed(e),
    };
    // The row runs from now (its timeout applies) and links to the remote run.
    if let Some(ledger) = state.cron_scheduler.runs() {
        ledger.run_on_attached(run_id, &host, &remote_run, agentmux_common::time::now_ms());
    }
    follow(state.clone(), run_id.to_string(), slug, host, remote_run);
    ActionOutcome::Drone
}

/// The remote run's id from the answer to `drone.fire`, or why there is none, in words for the job's row.
pub(crate) fn started(host: &str, answer: &RemoteOpResult) -> Result<String, String> {
    if answer.status != OpStatus::Done {
        let said = answer.result.get("message").and_then(Value::as_str).unwrap_or_default();
        // A drone that is not there is `target_missing`, as a machine that is not.
        if said.starts_with("NOT_FOUND") {
            return Err(format!("{}: {host} has no drone of that name", reason::TARGET_MISSING));
        }
        let why = answer.refused_reason.clone().or_else(|| answer.result.get("error").and_then(Value::as_str).map(str::to_string)).unwrap_or_else(|| "no reason given".to_string());
        return Err(format!("{host} did not start it ({why})"));
    }
    if answer.result.get("asked") == Some(&json!(true)) {
        return Err(format!("{host} asked its owner first and did not start it: give this job's agent that drone there to run it without asking"));
    }
    answer.result.get("run_id").and_then(Value::as_str).map(str::to_string).ok_or_else(|| format!("{host} answered with no run id"))
}

/// Read the remote run's status until it ends, and close the job's row with it.
fn follow(state: AppState, run_id: String, slug: String, host: String, remote_run: String) {
    tokio::spawn(async move {
        let began = std::time::Instant::now();
        let mut failures = 0u32;
        loop {
            tokio::time::sleep(POLL).await;
            let Some(ledger) = state.cron_scheduler.runs().cloned() else { return };
            // The row was closed another way (its timeout, a cancel, a restart): nobody is waiting for the answer.
            if !ledger.run_is_open(&run_id) {
                return;
            }
            let answer = send::call(&state, &slug, &host, "drone.run_status", json!({ "run_id": remote_run }), "reading the status of a run it started").await;
            if answer.status == OpStatus::Done {
                failures = 0;
                if let Some((ok, summary)) = closing(&host, &answer.result) {
                    ledger.turn_finished_with_outcome(
                        &run_id,
                        if ok { infra::OK } else { infra::ERROR },
                        None,
                        &summary,
                        if ok { "ok" } else { "failed" },
                    );
                    return;
                }
            } else {
                failures += 1;
                if failures >= GONE_AFTER {
                    ledger.turn_finished(&run_id, infra::INTERRUPTED, None, &format!("{host} stopped answering (target_gone)"));
                    return;
                }
            }
            if began.elapsed() > GIVE_UP {
                ledger.turn_finished(&run_id, infra::INTERRUPTED, None, &format!("the run on {host} did not end within a day"));
                return;
            }
        }
    });
}

#[cfg(test)]
#[path = "drone_run_on_tests.rs"]
mod tests;
