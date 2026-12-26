// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! `Agents retire` and its steps (`POST /api/v1/agent/retire`) and the loop's two jobs: proposing by rule and carrying out a
//! countdown that ran out.

use super::*;
use crate::backend::storage::agents::test_agent_def;
use crate::registry::{AgentSeat, DefinitionStore};
use crate::server::tests::test_state;
use std::sync::Arc;

fn seated_state() -> (AppState, tempfile::TempDir) {
    let state = test_state();
    let dir = tempfile::tempdir().unwrap();
    state.mstore.set_def_registry(Arc::new(DefinitionStore::open(dir.path().join("definitions")).unwrap()));
    (state, dir)
}

/// An agent made `created_at` ago (ms since the epoch): 1 is long ago, so it counts as idle for years.
fn agent(state: &AppState, name: &str, agent_type: &str, created_at: i64) -> AgentDefinition {
    let id = uuid::Uuid::new_v4().to_string();
    let mut def = test_agent_def(&id, name, "claude", agent_type, created_at, "");
    state.mstore.agent_def_insert(&mut def).unwrap();
    state.mstore.agent_def_get(&id).unwrap().unwrap()
}

fn seat(state: &AppState, who: &AgentDefinition, role: &str, lead: Option<&AgentDefinition>) {
    state.mstore.agent_seat_set(&who.id, Some(&AgentSeat { role: role.into(), lead: lead.map(|l| l.id.clone()), ..AgentSeat::default() })).unwrap();
}

async fn call(state: &AppState, caller: Option<&AgentDefinition>, body: Value) -> (StatusCode, Value) {
    let caller = caller.map(|d| Extension(Caller::Agent { uid: d.id.clone() }));
    let req: RetireRequest = serde_json::from_value(body).unwrap();
    let resp = handle_agent_retire(State(state.clone()), caller, Json(req)).await;
    let status = resp.status();
    let bytes = axum::body::to_bytes(resp.into_body(), usize::MAX).await.unwrap();
    (status, serde_json::from_slice(&bytes).unwrap_or(Value::Null))
}

/// Hidden as the lists see it: the channel's row and the shared record the lists overlay on it must both say so.
async fn call_bring_back(state: &AppState, who: &AgentDefinition) -> (StatusCode, Value) {
    let req: crate::server::app_api::agent_handover::HandoverRequest = serde_json::from_value(json!({ "agent": who.slug })).unwrap();
    let caller = Some(Extension(Caller::Agent { uid: who.id.clone() }));
    let resp = crate::server::app_api::agent_handover::handle_agent_bring_back(State(state.clone()), caller, Json(req)).await;
    let status = resp.status();
    let bytes = axum::body::to_bytes(resp.into_body(), usize::MAX).await.unwrap();
    (status, serde_json::from_slice(&bytes).unwrap_or(Value::Null))
}

fn hidden(state: &AppState, who: &AgentDefinition) -> bool {
    let row = state.mstore.agent_def_get(&who.id).unwrap().unwrap().user_hidden == 1;
    let listed = state.mstore.agent_def_list().unwrap().into_iter().find(|d| d.id == who.id).unwrap().user_hidden == 1;
    let shared = state.mstore.shared_def_registry().and_then(|reg| reg.get(&who.id).ok().flatten()).map(|r| r.data.user_hidden == 1);
    assert_eq!(row, listed, "the channel's row and the list agree");
    if let Some(shared) = shared {
        assert_eq!(shared, listed, "the shared record and the list agree");
    }
    listed
}

#[test]
fn the_hard_rules_forbid_whatever_the_idle_time() {
    let now = 1_800_000_000_000;
    let fine = Facts { user_owned: true, ..Facts::default() };
    assert_eq!(blocker(&fine, now), None);
    assert!(blocker(&Facts { running: true, ..fine.clone() }, now).is_some());
    assert!(blocker(&Facts { holds_task: true, ..fine.clone() }, now).is_some());
    assert!(blocker(&Facts { is_lead: true, ..fine.clone() }, now).is_some());
    assert!(blocker(&Facts { is_super: true, ..fine.clone() }, now).is_some());
    assert!(blocker(&Facts { user_owned: false, ..fine }, now).is_some());
}

#[tokio::test]
async fn a_request_starts_a_countdown_anyone_can_keep_and_a_new_one_is_blocked_for_90_days() {
    let (state, _keep) = seated_state();
    let (lead, lost, other) = (agent(&state, "Lead", "host", 1), agent(&state, "Lost", "host", 1), agent(&state, "Other", "host", 1));
    seat(&state, &lead, "leader", None);

    let (status, body) = call(&state, Some(&lead), json!({ "step": "retire", "agent": lost.slug, "reason": "a finished trial" })).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["proposed"], json!(true));
    assert_eq!(body["retirement"]["proposed_by"], json!(lead.slug), "recorded as who asked");
    assert_eq!(body["retirement"]["reason"], json!("a finished trial"));

    let (_, again) = call(&state, Some(&lead), json!({ "step": "retire", "agent": lost.slug, "reason": "again" })).await;
    assert_eq!(again["proposed"], json!(false));

    let (status, body) = call(&state, Some(&other), json!({ "step": "retire_keep", "agent": lost.slug })).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["retirement"]["kept_by"], json!(other.slug));
    let (_, blocked) = call(&state, Some(&lead), json!({ "step": "retire", "agent": lost.slug, "reason": "still lost" })).await;
    assert!(blocked["kept_until_ms"].is_i64(), "{blocked}");
    let (status, _) = call(&state, Some(&other), json!({ "step": "retire_keep", "agent": lost.slug })).await;
    assert_eq!(status, StatusCode::CONFLICT, "nothing is counting down any more");
}

#[tokio::test]
async fn what_is_needed_or_not_an_agent_of_the_host_is_refused() {
    let (state, _keep) = seated_state();
    let (lead, worker, boxed) = (agent(&state, "Lead", "host", 1), agent(&state, "Worker", "host", 1), agent(&state, "Boxed", "container", 1));
    seat(&state, &lead, "leader", None);
    seat(&state, &worker, "worker", Some(&lead));
    for (name, target) in [("a lead", &lead.slug), ("a container agent", &boxed.slug)] {
        let who = if name == "a lead" { &worker } else { &lead };
        let (status, body) = call(&state, Some(who), json!({ "step": "retire", "agent": target, "reason": "lost" })).await;
        assert_eq!(status, StatusCode::CONFLICT, "{name}: {body}");
    }
    let (status, body) = call(&state, Some(&lead), json!({ "step": "retire", "agent": lead.slug, "reason": "lost" })).await;
    assert_eq!(status, StatusCode::CONFLICT, "not itself: {body}");
    let (status, _) = call(&state, Some(&lead), json!({ "step": "retire", "agent": worker.slug })).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "a reason is needed");
    assert!(state.id_store.retirements_in(record::state::PROPOSED).unwrap().is_empty());
}

#[tokio::test]
async fn an_agent_with_an_unfinished_task_is_not_proposed_even_when_it_cannot_be_claimed_yet() {
    use crate::backend::storage::work_queue::{work_state, WorkItem};
    let (state, _keep) = seated_state();
    let (lead, busy) = (agent(&state, "Lead", "host", 1), agent(&state, "Busy", "host", 1));
    seat(&state, &lead, "leader", None);
    let item = WorkItem {
        id: "w-later".into(),
        title: "later".into(),
        payload: "p".into(),
        kind: String::new(),
        target_agent: busy.slug.clone(),
        target_group: String::new(),
        priority: 0,
        state: work_state::HELD.into(),
        claimed_by: String::new(),
        target_agent_uid: busy.id.clone(),
        claimed_by_uid: String::new(),
        claim_expires: None,
        attempts: 0,
        max_attempts: 3,
        created_by: "tester".into(),
        created_by_uid: String::new(),
        created_at: 1000,
        updated_at: 1000,
        not_before: Some(i64::MAX / 2),
        result: String::new(),
    };
    state.work_store.work_queue_enqueue(&item).unwrap();
    let (status, body) = call(&state, Some(&lead), json!({ "step": "retire", "agent": busy.slug, "reason": "lost" })).await;
    assert_eq!(status, StatusCode::CONFLICT, "{body}");
    assert!(body["error"].as_str().unwrap().contains("holds a task"), "{body}");
}

#[tokio::test]
async fn only_a_lead_a_leader_or_the_person_ends_a_countdown_at_once() {
    let (state, _keep) = seated_state();
    let (lead, lost, stranger) = (agent(&state, "Lead", "host", 1), agent(&state, "Lost", "host", 1), agent(&state, "Stranger", "host", 1));
    seat(&state, &lead, "leader", None);
    seat(&state, &lost, "specialist", Some(&lead));
    let (status, body) = call(&state, Some(&stranger), json!({ "step": "retire_now", "agent": lost.slug, "reason": "lost" })).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
    let (status, body) = call(&state, Some(&lead), json!({ "step": "retire_now", "agent": lost.slug, "reason": "lost" })).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["retirement"]["accelerated_by"], json!(lead.slug));
    assert_eq!(state.id_store.retirements_due(i64::MAX).unwrap().len(), 1);
}

#[tokio::test]
async fn a_countdown_that_runs_out_archives_and_hides_the_agent_and_restore_shows_it_again() {
    let (state, _keep) = seated_state();
    let out = tempfile::tempdir().unwrap();
    let (lead, lost) = (agent(&state, "Lead", "host", 1), agent(&state, "Lost", "host", 1));
    seat(&state, &lead, "leader", None);
    state.id_store.agent_native_memory_upsert(&lost.id, "notes.md", "remember", None, "", 8, 1).unwrap();

    let (status, body) = call(&state, Some(&lead), json!({ "step": "retire_now", "agent": lost.slug, "reason": "a finished trial" })).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let now = agentmux_common::time::now_ms() + 1;
    assert_eq!(execute_due(&state, out.path(), now).await, 1);

    assert!(hidden(&state, &lost), "it is in no list now");
    // It starts nowhere, however it is opened: the one admission gate every start passes through refuses it.
    let mark = state.mstore.agent_handover_get(&lost.id).unwrap().unwrap();
    assert_eq!(mark.state, crate::registry::Handover::RETIRED);
    let refusal = crate::backend::agent_admission::handed_over_check(&state.mstore, &lost.id, "Lost").unwrap();
    assert!(refusal.contains("retired"), "{refusal}");
    let (status, body) = call_bring_back(&state, &lost).await;
    assert_eq!(status, StatusCode::CONFLICT, "bring_back does not undo a retirement: {body}");
    let row = state.id_store.retirement_latest(&lost.id).unwrap().unwrap();
    assert_eq!(row.state, record::state::RETIRED);
    assert_eq!(row.retired_by, lead.slug);
    let file = std::path::PathBuf::from(&row.archive_path);
    assert!(file.starts_with(out.path()), "the archive is under the retired store: {file:?}");
    let mut r = crate::backend::agent_archive::ArchiveReader::open(std::fs::File::open(&file).unwrap(), crate::backend::agent_archive::Limits::default()).unwrap();
    r.verify_all().unwrap();
    assert_eq!(r.read_part_bytes("memory/notes.md", 1 << 20).unwrap(), b"remember");
    assert!(!row.archive_hash.is_empty());
    assert_eq!(state.mstore.agent_def_get(&lost.id).unwrap().unwrap().name, "Lost", "nothing is deleted");

    let (_, listed) = call(&state, None, json!({ "step": "retired" })).await;
    assert_eq!(listed["retired"].as_array().unwrap().len(), 1);

    // After an update the archive is in the new version's store: the record is told with the path it has there.
    let carried = tempfile::tempdir().unwrap();
    assert_eq!(in_this_store(row.clone(), carried.path()).archive_path, row.archive_path, "no copy there: told as recorded");
    let copy = carried.path().join(file.file_name().unwrap());
    std::fs::copy(&file, &copy).unwrap();
    assert_eq!(std::path::PathBuf::from(in_this_store(row.clone(), carried.path()).archive_path), copy);

    let (status, body) = call(&state, Some(&lead), json!({ "step": "retire_restore", "agent": lost.slug })).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert!(!hidden(&state, &lost));
    assert!(state.mstore.agent_handover_get(&lost.id).unwrap().is_none(), "the retired mark is gone");
    assert_eq!(state.id_store.retirement_latest(&lost.id).unwrap().unwrap().restored_by, lead.slug);
    let (status, _) = call(&state, Some(&lead), json!({ "step": "retire_restore", "agent": lost.slug })).await;
    assert_eq!(status, StatusCode::CONFLICT, "it is not retired now");
}

#[tokio::test]
async fn a_retirement_keeps_the_warning_that_the_saved_model_route_could_not_be_read() {
    let (state, _keep) = seated_state();
    let out = tempfile::tempdir().unwrap();
    let (lead, lost) = (agent(&state, "Lead", "host", 1), agent(&state, "Lost", "host", 1));
    seat(&state, &lead, "leader", None);
    let content_type = crate::backend::model_gateway::launch::CONTENT_TYPE.to_string();
    let unreadable = crate::backend::storage::AgentContent { agent_id: lost.id.clone(), content_type, content: "{not json".into(), updated_at: 1 };
    state.mstore.agent_content_set(&unreadable).unwrap();

    let (status, body) = call(&state, Some(&lead), json!({ "step": "retire_now", "agent": lost.slug, "reason": "a finished trial" })).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(execute_due(&state, out.path(), agentmux_common::time::now_ms() + 1).await, 1);

    let row = state.id_store.retirement_latest(&lost.id).unwrap().unwrap();
    assert!(row.detached.contains("saved model route can't be read"), "{}", row.detached);
}

#[tokio::test]
async fn retiring_pauses_scheduled_jobs_with_reason_and_restore_leaves_them_paused() {
    let (mut state, _keep) = seated_state();
    crate::server::cron::use_test_store_for_jobs(&mut state);
    let out = tempfile::tempdir().unwrap();
    let (lead, lost) = (agent(&state, "Lead", "host", 1), agent(&state, "Lost", "host", 1));
    seat(&state, &lead, "leader", None);
    let mut job = crate::backend::cron::test_job("lost-job", "check in", &lost.slug, &lost.id, &lost.id);
    job.created_by = lost.slug.clone();
    state.mstore.cron_create(&job).unwrap();

    let (status, body) = call(&state, Some(&lead), json!({ "step": "retire_now", "agent": lost.slug, "reason": "a finished trial" })).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(execute_due(&state, out.path(), agentmux_common::time::now_ms() + 1).await, 1);
    let paused = state.mstore.cron_get("lost-job").unwrap().unwrap();
    assert!(!paused.enabled, "retiring pauses the job");
    assert_eq!(paused.paused_reason, "owner retired");

    let (status, body) = call(&state, Some(&lead), json!({ "step": "retire_restore", "agent": lost.slug })).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let still = state.mstore.cron_get("lost-job").unwrap().unwrap();
    assert!(!still.enabled, "restore leaves the job paused");
    assert_eq!(still.paused_reason, "owner retired");
    assert_eq!(body["paused_jobs"][0]["id"], "lost-job");
    assert_eq!(body["paused_jobs"][0]["reason"], "owner retired");
    assert!(body["note"].as_str().unwrap().contains("stay paused"), "{body}");
}

#[tokio::test]
async fn an_agent_needed_again_when_its_countdown_ends_is_kept_not_retired() {
    let (state, _keep) = seated_state();
    let out = tempfile::tempdir().unwrap();
    let (lead, lost, newcomer) = (agent(&state, "Lead", "host", 1), agent(&state, "Lost", "host", 1), agent(&state, "Newcomer", "host", 1));
    seat(&state, &lead, "leader", None);
    call(&state, Some(&lead), json!({ "step": "retire_now", "agent": lost.slug, "reason": "lost" })).await;
    // Meanwhile it was made the lead of another agent.
    seat(&state, &newcomer, "worker", Some(&lost));

    assert_eq!(execute_due(&state, out.path(), agentmux_common::time::now_ms() + 1).await, 0);
    assert!(!hidden(&state, &lost));
    let row = state.id_store.retirement_latest(&lost.id).unwrap().unwrap();
    assert_eq!(row.state, record::state::KEPT);
    assert!(row.kept_by.contains("needed again"), "{}", row.kept_by);
    assert_eq!(std::fs::read_dir(out.path()).unwrap().count(), 0, "no archive was written");
}

#[tokio::test]
async fn the_rules_propose_only_agents_idle_long_enough_and_a_second_look_adds_nothing() {
    let (state, _keep) = seated_state();
    let now = agentmux_common::time::now_ms();
    let (old, fresh) = (agent(&state, "Old", "host", 1), agent(&state, "Fresh", "host", now));
    assert!(scan(&state, now) >= 1);
    let row = state.id_store.retirement_latest(&old.id).unwrap().unwrap();
    assert_eq!((row.state.as_str(), row.source.as_str(), row.proposed_by.as_str()), (record::state::PROPOSED, record::source::RULE, "AgentMux rules"));
    assert!(row.reason.contains("no seat"), "{}", row.reason);
    assert!(state.id_store.retirement_latest(&fresh.id).unwrap().is_none());
    assert_eq!(scan(&state, now), 0, "the countdown is already running");
}

/// A further lead is a lead for the work, not for the agent's life: it cannot end its countdown at once, but an agent that only
/// someone's further lead is not retired for being idle.
#[tokio::test]
async fn a_further_lead_cannot_retire_the_agent_but_is_kept_from_an_idle_retire() {
    let (state, _keep) = seated_state();
    let (boss, also, worker) = (agent(&state, "Boss", "host", 1), agent(&state, "Also", "host", 1), agent(&state, "Worker", "host", 1));
    seat(&state, &boss, "leader", None);
    state
        .mstore
        .agent_seat_set(&worker.id, Some(&AgentSeat { role: "specialist".into(), lead: Some(boss.id.clone()), also_leads: vec![also.id.clone()], ..AgentSeat::default() }))
        .unwrap();
    let (status, body) = call(&state, Some(&also), json!({ "step": "retire_now", "agent": worker.slug, "reason": "lost" })).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
    let (status, body) = call(&state, Some(&boss), json!({ "step": "retire_now", "agent": worker.slug, "reason": "lost" })).await;
    assert_eq!(status, StatusCode::OK, "{body}");

    let defs = state.mstore.agent_def_list().unwrap();
    let facts = facts_of(&state, &defs, agentmux_common::time::now_ms());
    let is_lead = |who: &AgentDefinition| facts.iter().find(|(d, _)| d.id == who.id).map(|(_, f)| f.is_lead);
    assert_eq!((is_lead(&boss), is_lead(&also), is_lead(&worker)), (Some(true), Some(true), Some(false)), "the primary and the further lead both lead someone");
}
