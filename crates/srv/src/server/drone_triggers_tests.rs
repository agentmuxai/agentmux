// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Tests for saving a drone's triggers, reconciling the scheduler rows, one-step drones and deleting a drone.

use super::*;
use crate::backend::storage::cron::CronJob;
use crate::backend::storage::drone_store::DroneStore;
use crate::drone::types::DroneDefinition;
use crate::drone::versions::revision_of;
use crate::server::drone_handlers::{delete_drone, upsert_drone, DeleteDroneReq};
use crate::server::tests::test_state;

#[test]
fn a_legacy_jobs_retries_do_not_carry_into_its_trigger() {
    let mut job = CronJob { id: "j".into(), name: "n".into(), trigger_kind: "manual".into(), ..Default::default() };
    job.policy.retries = 2;
    let t = DroneTrigger::from_job(&job);
    assert_eq!(t.policy.retries, 0);
    assert!(t.validate("d", false, agentmux_common::time::now_ms()).is_ok());
}

fn trigger(id: &str, name: &str) -> DroneTrigger {
    DroneTrigger {
        id: id.into(),
        name: name.into(),
        kind: "cron".into(),
        cron: "0 9 * * *".into(),
        tz: "UTC".into(),
        ..Default::default()
    }
}

fn drone(name: &str, triggers: Option<Vec<DroneTrigger>>) -> DroneDefinition {
    DroneDefinition { name: name.into(), triggers, ..Default::default() }
}

fn state_with_jobs() -> AppState {
    let mut state = test_state();
    crate::server::cron::use_test_store_for_jobs(&mut state);
    state
}

#[tokio::test]
async fn saving_a_drone_seeds_its_trigger_rows_and_updating_without_triggers_keeps_them() {
    let state = state_with_jobs();
    let saved = upsert_drone(&state, drone("nightly", Some(vec![trigger("t1", "morning")]))).unwrap();
    assert_eq!(saved.triggers().len(), 1);
    let store = crate::server::cron::jobs_store(&state).unwrap();
    let row = store.cron_get("t1").unwrap().expect("a scheduler row per trigger");
    assert_eq!(row.action_kind, "drone");
    assert_eq!(row.action["drone_id"], saved.id);
    assert_eq!(row.name, "morning");

    // An old caller that does not send triggers keeps the stored ones.
    let mut old_caller = saved.clone();
    old_caller.triggers = None;
    old_caller.description = "changed".into();
    let updated = upsert_drone(&state, old_caller).unwrap();
    assert_eq!(updated.triggers().len(), 1);
    assert_eq!(updated.description, "changed");
    assert!(store.cron_get("t1").unwrap().is_some());

    // The builder sending an empty list removes the trigger and its row.
    let mut cleared = updated.clone();
    cleared.triggers = Some(vec![]);
    upsert_drone(&state, cleared).unwrap();
    assert!(store.cron_get("t1").unwrap().is_none());
}

#[tokio::test]
async fn pause_changes_the_trigger_state_but_not_the_revision() {
    let state = state_with_jobs();
    let saved = upsert_drone(&state, drone("nightly", Some(vec![trigger("t1", "morning")]))).unwrap();
    let before = revision_of(&saved);
    state.id_store.drone_set_trigger_enabled(&saved.id, "t1", false, "paused by hand").unwrap();
    let after_drone = state.id_store.drone_get(&saved.id).unwrap().unwrap();
    assert!(!after_drone.triggers()[0].enabled);
    assert_eq!(after_drone.triggers()[0].paused_reason, "paused by hand");
    assert_eq!(revision_of(&after_drone), before, "pausing a trigger is not a graph edit");
    // A defined change moves it.
    let mut edited = after_drone.clone();
    edited.triggers.as_mut().unwrap()[0].cron = "0 10 * * *".into();
    assert_ne!(revision_of(&edited), before);
}

#[tokio::test]
async fn a_copied_drones_triggers_get_new_ids_and_start_paused() {
    let state = state_with_jobs();
    let one = upsert_drone(&state, drone("one", Some(vec![trigger("t1", "morning")]))).unwrap();
    let copy = upsert_drone(&state, drone("one copy", Some(vec![trigger("t1", "morning")]))).unwrap();
    let copied = &copy.triggers()[0];
    assert_ne!(copied.id, "t1");
    assert_ne!(copied.id, one.triggers()[0].id);
    assert!(!copied.enabled);
    assert_eq!(copied.paused_reason, "copied (paused)");
    assert_eq!(copied.name, "morning");
    let store = crate::server::cron::jobs_store(&state).unwrap();
    let row = store.cron_get(&copied.id).unwrap().unwrap();
    assert_eq!(row.action_kind, "drone");
    assert!(!row.enabled);
}

#[tokio::test]
async fn deleting_a_drone_removes_its_trigger_rows_and_keeps_its_runs() {
    let state = state_with_jobs();
    let saved = upsert_drone(&state, drone("doomed", Some(vec![trigger("t1", "morning")]))).unwrap();
    let run = crate::drone::types::DroneRun {
        id: "run-1".into(),
        drone_id: saved.id.clone(),
        status: "done".into(),
        started_at: 1,
        ended_at: 2,
        block_states: Default::default(),
        output: "ok".into(),
        error: String::new(),
    };
    state.mstore.drone_run_insert(&run).unwrap();
    assert!(delete_drone(&state, DeleteDroneReq { id: saved.id.clone() }).unwrap().deleted);
    let store = crate::server::cron::jobs_store(&state).unwrap();
    assert!(store.cron_get("t1").unwrap().is_none());
    assert_eq!(state.mstore.drone_runs_for(&saved.id, 10).unwrap().len(), 1, "runs stay in Runs");
}

#[tokio::test]
async fn a_resent_trigger_with_only_authorship_changes_is_not_fresh() {
    let state = state_with_jobs();
    let drone = DroneDefinition {
        id: "d-past".into(),
        name: "past".into(),
        triggers: Some(vec![DroneTrigger {
            id: "t-once".into(),
            name: "once".into(),
            enabled: false,
            paused_reason: "once fired".into(),
            kind: "once".into(),
            at: Some(1),
            ..Default::default()
        }]),
        ..Default::default()
    };
    state.id_store.drone_upsert(&drone).unwrap();
    let mut resent = state.id_store.drone_get("d-past").unwrap().unwrap();
    resent.triggers.as_mut().unwrap()[0].last_written_by = "agent:other".into();
    // A stale draft also tries to turn the self-disabled trigger back on; the unchanged definition keeps the stored
    // operational state.
    resent.triggers.as_mut().unwrap()[0].enabled = true;
    resent.triggers.as_mut().unwrap()[0].paused_reason.clear();
    let saved = upsert_drone(&state, resent).expect("an unchanged past once trigger is not revalidated as fresh");
    assert_eq!((saved.triggers()[0].enabled, saved.triggers()[0].paused_reason.as_str()), (false, "once fired"));
    assert_eq!(saved.triggers()[0].last_written_by, "agent:other");
}

#[tokio::test]
async fn a_prompt_job_is_one_step_drone_with_a_message_step() {
    let state = state_with_jobs();
    let store = crate::server::cron::jobs_store(&state).unwrap();
    let mut job = CronJob {
        id: "job-1".into(),
        name: "Say hi".into(),
        prompt: "say hi".into(),
        target: "agent-b".into(),
        owner: "uid-owner".into(),
        created_by: "agent-owner".into(),
        created_by_uid: "uid-owner".into(),
        enabled: true,
        trigger_kind: "cron".into(),
        expression: "0 9 * * *".into(),
        tz: "UTC".into(),
        action_kind: "message".into(),
        ..Default::default()
    };
    job.catch_up = "skip".into();
    store.cron_create(&job).unwrap();
    let drone_id = make_one_step_from_job(&state, &job, "agent:agent-owner").unwrap();
    let made = state.id_store.drone_get(&drone_id).unwrap().unwrap();
    assert_eq!(made.name, "Say hi");
    assert_eq!(made.triggers().len(), 1);
    assert_eq!(made.triggers()[0].id, "job-1");
    let step = made.graph.nodes.iter().find(|n| n.id == "act").unwrap();
    assert_eq!(step.data["kind"], "message");
    assert_eq!(step.data["to"], "agent-b");
    assert_eq!(step.data["body"], "say hi");
    assert_eq!(step.data["reply"], "ok");
    assert_eq!(made.graph.nodes.iter().filter(|n| n.data["kind"] == "response").count(), 1);
    let row = store.cron_get("job-1").unwrap().unwrap();
    assert_eq!(row.action_kind, "drone");
    assert_eq!(row.action["drone_id"], drone_id);
}

#[tokio::test]
async fn an_edited_trigger_sent_as_on_does_not_switch_a_paused_one_on() {
    let state = state_with_jobs();
    let saved = upsert_drone(&state, drone("nightly", Some(vec![trigger("t1", "morning")]))).unwrap();
    state.id_store.drone_set_trigger_enabled(&saved.id, "t1", false, "paused by hand").unwrap();
    // The window read the drone before the pause, and its trigger was renamed there.
    let mut stale = saved.clone();
    stale.triggers.as_mut().unwrap()[0].name = "mornings".into();
    let after = upsert_drone(&state, stale).unwrap();
    let t = &after.triggers()[0];
    assert_eq!((t.name.as_str(), t.enabled, t.paused_reason.as_str()), ("mornings", false, "paused by hand"));
}

/// A save that changes a one-time trigger and switches it off calls off the run that waits for its agent.
#[tokio::test]
async fn saving_a_one_time_trigger_as_off_ends_its_waiting_run() {
    let state = state_with_jobs();
    let ledger = crate::backend::jobs::RunLedger::new(state.identity_store.clone(), Some(state.mstore.clone()), state.broker.clone());
    ledger.install_jobs(state.mstore.clone());
    state.cron_scheduler.install_runs(ledger.clone());
    let now = agentmux_common::time::now_ms();
    let mut once = trigger("t-once", "later");
    (once.kind, once.cron, once.at, once.enabled) = ("once".into(), String::new(), Some(now + 3_600_000), true);
    let saved = upsert_drone(&state, drone("reminder", Some(vec![once]))).unwrap();
    let row = crate::server::cron::jobs_store(&state).unwrap().cron_get("t-once").unwrap().unwrap();
    let crate::backend::jobs::Begin::Run(run_id) = ledger.begin_cron(&row, "schedule", row.once_at_ms, "scheduler") else { panic!("no ledger row") };
    state.identity_store.job_run_set_undelivered(&run_id, "pending", "target_stopped", now).unwrap();

    let mut off = saved.clone();
    let t = &mut off.triggers.as_mut().unwrap()[0];
    (t.name, t.enabled) = ("not now".into(), false);
    upsert_drone(&state, off).unwrap();
    let run = state.identity_store.job_run_get(&run_id).unwrap().unwrap();
    assert_eq!((run.reason.as_str(), run.ended_at_ms.is_some()), ("paused", true), "{run:?}");
}

/// Each try of a message run whose agent isn't there replaces the unsent try before it: one run, not one more failed
/// run every time.
#[tokio::test]
async fn a_waiting_message_run_keeps_one_drone_run_however_often_it_is_tried() {
    let state = state_with_jobs();
    let ledger = crate::backend::jobs::RunLedger::new(state.identity_store.clone(), Some(state.mstore.clone()), state.broker.clone());
    ledger.install_jobs(state.mstore.clone());
    state.cron_scheduler.install_runs(ledger.clone());
    let job = CronJob {
        id: "job-w".into(),
        name: "Remind".into(),
        prompt: "stretch".into(),
        target: "nobody-here".into(),
        action_kind: "message".into(),
        trigger_kind: "cron".into(),
        expression: "0 9 * * *".into(),
        tz: "UTC".into(),
        ..Default::default()
    };
    let wf = DroneDefinition { id: "d-wait".into(), name: "Remind".into(), graph: crate::backend::storage::drone_types::one_step_graph(&job), ..Default::default() };
    state.id_store.drone_upsert(&wf).unwrap();
    let now = agentmux_common::time::now_ms();
    let crate::backend::jobs::Begin::Run(run_id) = ledger.begin_cron(&job, "schedule", Some(now), "scheduler") else { panic!("no ledger row") };

    for _ in 0..3 {
        let tried = crate::server::drone_handlers::start_job_drone_run(&state, "d-wait", serde_json::json!({}), (&run_id, None)).await;
        assert!(tried.is_err(), "nobody to send it to");
        state.identity_store.job_run_set_undelivered(&run_id, "pending", "target_stopped", now).unwrap();
    }

    let runs = state.mstore.drone_runs_for("d-wait", 10).unwrap();
    assert_eq!(runs.len(), 1, "{:?}", runs.iter().map(|r| (&r.status, &r.error)).collect::<Vec<_>>());
    let row = state.identity_store.job_run_get(&run_id).unwrap().unwrap();
    assert_eq!(row.links["drone_run_id"], serde_json::json!(runs[0].id), "the row points at the run that is kept");
}
