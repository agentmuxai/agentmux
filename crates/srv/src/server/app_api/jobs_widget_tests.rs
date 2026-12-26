// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

use super::*;
use crate::backend::cron::test_job;
use crate::backend::jobs::RunLedger;
use crate::backend::storage::job_runs::infra;
use crate::drone::types::{DroneDefinition, DroneTrigger};

/// A state whose cron store and run ledger are its test store.
fn state() -> AppState {
    let mut state = crate::server::tests::test_state();
    crate::server::cron::use_test_store_for_jobs(&mut state);
    let ledger = RunLedger::new(state.identity_store.clone(), None, state.broker.clone());
    state.cron_scheduler.install_runs(ledger);
    state
}

fn job(state: &AppState, id: &str, name: &str) {
    let mut job = test_job(id, "PRIVATE brief: write to the client", "helper", "uid-PRIVATE-target", "uid-PRIVATE-owner");
    job.name = name.to_string();
    job.created_at = agentmux_common::time::now_ms() / 1000;
    state.mstore.cron_create(&job).unwrap();
}

fn finished(state: &AppState, job_id: &str, how: &str, cost: Option<f64>) {
    let mut run = JobRun::new(&uuid::Uuid::new_v4().to_string(), job_id, "cron", "n", "schedule", run_state::FINISHED, agentmux_common::time::now_ms() - 1_000);
    run.infra = how.to_string();
    run.summary = "PRIVATE answer".to_string();
    run.reason = "PRIVATE reason".to_string();
    run.block_id = "PRIVATE-block".to_string();
    run.account_id = "PRIVATE-account".to_string();
    run.cost_usd = cost.unwrap_or_default();
    run.cost_known = cost.is_some();
    state.cron_scheduler.runs().unwrap().store().job_run_insert(&run).unwrap();
}

fn of<'a>(list: &'a Value, id: &str) -> &'a Value {
    list["drones"].as_array().unwrap().iter().find(|j| j["id"] == id).unwrap_or_else(|| panic!("{id} in {list}"))
}

#[tokio::test(flavor = "multi_thread")]
async fn a_job_shows_when_it_runs_how_the_last_run_went_and_what_it_cost() {
    let state = state();
    job(&state, "morning", "Morning round");
    finished(&state, "morning", infra::ERROR, Some(0.5));
    let list = list_for_widget(&state).await.unwrap();
    let j = of(&list, "morning");
    assert_eq!((j["name"].as_str(), j["state"].as_str(), j["source"].as_str(), j["action"].as_str()), (Some("Morning round"), Some("active"), Some("cron"), Some("message")));
    assert!(j["nextRunAt"].as_i64().is_some_and(|n| n > agentmux_common::time::now_ms()), "{j}");
    assert_eq!((j["lastRun"]["state"].as_str(), j["lastRun"]["failed"].as_bool(), j["failing"].as_bool()), (Some(run_state::FINISHED), Some(true), Some(true)));
    assert_eq!(j["cost"]["weekUsd"], 0.5);
    assert!(j["caps"]["dayUsd"].as_f64().is_some_and(|c| c > 0.0) && j["caps"]["over"] == false, "{j}");
    assert_eq!(list["allPaused"], false);
    assert_eq!(list["allPausedSince"], Value::Null);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_job_never_carries_its_brief_a_runs_answer_or_an_internal_id() {
    let state = state();
    job(&state, "j", "Weekly review");
    finished(&state, "j", infra::OK, None);
    let list = list_for_widget(&state).await.unwrap();
    let text = list.to_string();
    for hidden in ["PRIVATE brief", "PRIVATE answer", "PRIVATE reason", "PRIVATE-block", "PRIVATE-account"] {
        assert!(!text.contains(hidden), "{hidden} in {text}");
    }
    let mut keys: Vec<&str> = of(&list, "j").as_object().unwrap().keys().map(String::as_str).collect();
    keys.sort_unstable();
    assert_eq!(keys, ["action", "agent", "caps", "cost", "failing", "id", "lastRun", "missed", "name", "nextRunAt", "owner", "source", "state", "trigger"]);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_schedule_with_no_name_is_called_after_its_drone_never_after_what_it_says() {
    let state = state();
    let unnamed = DroneTrigger { id: "t1".into(), kind: "cron".into(), cron: "0 9 * * *".into(), tz: "UTC".into(), ..Default::default() };
    let drone = DroneDefinition { name: "Nightly".into(), description: "PRIVATE words".into(), triggers: Some(vec![unnamed]), ..Default::default() };
    crate::server::drone_handlers::upsert_drone(&state, drone).unwrap();
    let list = list_for_widget(&state).await.unwrap();
    assert_eq!(of(&list, "t1")["name"], "Nightly on a schedule");
    assert!(!list.to_string().contains("PRIVATE"), "{list}");
}

/// A drone on a schedule (the trigger is `id`) with a Message step to each of `to`. Returns the drone's own id.
fn drone(state: &AppState, id: &str, to: &[&str]) -> String {
    let steps: Vec<Value> = to
        .iter()
        .enumerate()
        .map(|(i, to)| json!({ "id": format!("tell{i}"), "data": { "kind": "message", "to": to, "body": "PRIVATE brief" } }))
        .chain([json!({ "id": "out", "data": { "kind": "response", "body": "PRIVATE result" } })])
        .collect();
    let trigger = DroneTrigger { id: id.into(), name: id.into(), kind: "cron".into(), cron: "0 9 * * *".into(), tz: "UTC".into(), ..Default::default() };
    let graph = serde_json::from_value(json!({ "nodes": steps, "edges": [] })).unwrap();
    let drone = DroneDefinition { name: format!("Drone {id}"), graph, triggers: Some(vec![trigger]), ..Default::default() };
    crate::server::drone_handlers::upsert_drone(state, drone).unwrap().id
}

#[tokio::test(flavor = "multi_thread")]
async fn a_drone_names_the_one_agent_its_steps_message_and_nothing_else_of_them() {
    let state = state();
    let mut helper: crate::backend::storage::AgentDefinition = serde_json::from_value(json!({
        "id": "uid-helper", "slug": "helper", "name": "Helper", "icon": "robot", "provider": "claude", "description": "", "created_at": 1,
    }))
    .unwrap();
    state.mstore.agent_def_insert(&mut helper).unwrap();
    let by_hand = drone(&state, "one", &["helper"]);
    finished(&state, &by_hand, infra::OK, None);
    drone(&state, "same", &["Helper", "uid-helper"]);
    drone(&state, "elsewhere", &["far-away"]);
    drone(&state, "two", &["helper", "far-away"]);
    drone(&state, "none", &[]);

    let list = list_for_widget(&state).await.unwrap();

    let agent = |id: &str| of(&list, id)["agent"].clone();
    assert_eq!((agent("one"), agent(&by_hand)), (json!("helper"), json!("helper")), "its schedule and its runs by hand");
    assert_eq!(agent("same"), "helper", "one agent, written two ways");
    assert_eq!(agent("elsewhere"), "far-away", "an agent this computer doesn't know, as written");
    assert_eq!((agent("two"), agent("none")), (Value::Null, Value::Null));
    assert!(!list.to_string().contains("PRIVATE"), "{list}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_cost_no_run_reported_and_a_run_that_never_was_are_null() {
    let state = state();
    job(&state, "new", "Never ran");
    job(&state, "quiet", "Ran, said no cost");
    finished(&state, "quiet", infra::OK, None);
    let list = list_for_widget(&state).await.unwrap();
    assert_eq!((&of(&list, "new")["lastRun"], &of(&list, "new")["cost"]), (&Value::Null, &Value::Null));
    assert_eq!(of(&list, "quiet")["cost"], Value::Null);
    assert_eq!(of(&list, "quiet")["lastRun"]["failed"], false);
}

/// A run of `job_id` that started `ago_ms` ago.
fn ran(state: &AppState, job_id: &str, how: &str, ago_ms: i64, change: impl FnOnce(&mut JobRun)) {
    let mut run = JobRun::new(&uuid::Uuid::new_v4().to_string(), job_id, "cron", "n", "schedule", how, agentmux_common::time::now_ms() - ago_ms);
    change(&mut run);
    state.cron_scheduler.runs().unwrap().store().job_run_insert(&run).unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn todays_cost_is_null_when_only_an_earlier_day_reported_one() {
    let state = state();
    job(&state, "earlier", "Reported two days ago");
    ran(&state, "earlier", run_state::FINISHED, 2 * 86_400_000, |r| {
        r.infra = infra::OK.to_string();
        r.cost_usd = 0.5;
        r.cost_known = true;
    });
    let list = list_for_widget(&state).await.unwrap();
    assert_eq!(of(&list, "earlier")["cost"], json!({ "todayUsd": null, "weekUsd": 0.5 }));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_run_that_did_not_start_says_why_in_a_fixed_word() {
    let state = state();
    job(&state, "closed", "AgentMux wasn't running");
    ran(&state, "closed", run_state::SKIPPED, 1_000, |r| r.reason = reason::APP_NOT_RUNNING.to_string());
    job(&state, "words", "Somebody else's words");
    ran(&state, "words", run_state::SKIPPED, 1_000, |r| r.reason = "PRIVATE reason".to_string());
    let list = list_for_widget(&state).await.unwrap();
    assert_eq!((&of(&list, "closed")["lastRun"]["reason"], &of(&list, "closed")["lastRun"]["state"]), (&json!("closed"), &json!("skipped")));
    assert_eq!(of(&list, "words")["lastRun"]["reason"], Value::Null, "text that isn't one of ours stays here");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_run_that_was_due_and_did_not_start_says_when_it_was_due() {
    let state = state();
    let due = agentmux_common::time::now_ms() - 120_000;
    for (id, how) in [("missed", run_state::MISSED), ("pending", run_state::PENDING), ("ran", run_state::FINISHED)] {
        job(&state, id, id);
        ran(&state, id, how, 60_000, |r| r.scheduled_for_ms = Some(due));
    }
    let list = list_for_widget(&state).await.unwrap();
    let started = |id: &str| of(&list, id)["lastRun"]["startedAt"].as_i64().unwrap();
    assert_eq!((started("missed"), started("pending")), (due, due), "noticed a minute later");
    assert!(started("ran") > due, "a run that did start says when it did");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_pause_of_every_job_says_since_when() {
    let state = state();
    let before = agentmux_common::time::now_ms();
    state.cron_scheduler.runs().unwrap().set_paused_all(true, "operator").unwrap();
    let list = list_for_widget(&state).await.unwrap();
    assert_eq!(list["allPaused"], true);
    assert!(list["allPausedSince"].as_i64().is_some_and(|at| at >= before), "{list}");
}
