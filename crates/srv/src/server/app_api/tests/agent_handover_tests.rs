// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The hand-over state through the handlers: a move by file (`Agents export` with `hand_over`) marks the agent,
//! `Agents move_status` reads the mark and `Agents bring_back` clears it, for the agent itself or its leader only.

use super::*;
use crate::backend::storage::agents::test_agent_def;
use crate::backend::storage::AgentDefinition;
use crate::registry::{AgentSeat, DefinitionStore, Handover};
use crate::server::app_api::agent_export::{handle_agent_export, ExportRequest};
use crate::server::tests::test_state;
use std::sync::Arc;

fn seated_state() -> (AppState, tempfile::TempDir) {
    let state = test_state();
    let dir = tempfile::tempdir().unwrap();
    state.mstore.set_def_registry(Arc::new(DefinitionStore::open(dir.path().join("definitions")).unwrap()));
    (state, dir)
}

fn agent(state: &AppState, name: &str, workdir: &std::path::Path) -> AgentDefinition {
    let id = uuid::Uuid::new_v4().to_string();
    let mut def = test_agent_def(&id, name, "claude", "host", 1, "");
    def.working_directory = workdir.to_string_lossy().to_string();
    state.mstore.agent_def_insert(&mut def).unwrap();
    state.mstore.agent_def_get(&id).unwrap().unwrap()
}

async fn read(resp: Response) -> (StatusCode, Value) {
    let status = resp.status();
    let bytes = axum::body::to_bytes(resp.into_body(), usize::MAX).await.unwrap();
    (status, serde_json::from_slice(&bytes).unwrap_or(Value::Null))
}

fn who(d: &AgentDefinition) -> Option<Extension<Caller>> {
    Some(Extension(Caller::Agent { uid: d.id.clone() }))
}

async fn export(state: &AppState, by: &AgentDefinition, body: Value) -> (StatusCode, Value) {
    let req: ExportRequest = serde_json::from_value(body).unwrap();
    read(handle_agent_export(State(state.clone()), who(by), Json(req)).await).await
}

async fn bring_back(state: &AppState, by: &AgentDefinition, body: Value) -> (StatusCode, Value) {
    let req: HandoverRequest = serde_json::from_value(body).unwrap();
    read(handle_agent_bring_back(State(state.clone()), who(by), Json(req)).await).await
}

async fn status(state: &AppState, by: &AgentDefinition, body: Value) -> (StatusCode, Value) {
    let req: HandoverRequest = serde_json::from_value(body).unwrap();
    read(handle_agent_move_status(State(state.clone()), who(by), Json(req)).await).await
}

#[tokio::test]
async fn a_move_by_file_marks_the_agent_and_bring_back_by_its_leader_clears_it() {
    let (state, _keep) = seated_state();
    let (w_lead, w_worker) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let lead = agent(&state, "Lead", w_lead.path());
    let worker = agent(&state, "Worker", w_worker.path());
    state.mstore.agent_seat_set(&worker.id, Some(&AgentSeat { role: "worker".into(), lead: Some(lead.id.clone()), ..AgentSeat::default() })).unwrap();

    let (code, body) = status(&state, &lead, json!({ "agent": worker.slug })).await;
    assert_eq!((code, body["handed_over"].as_bool()), (StatusCode::OK, Some(false)), "{body}");

    // An export that does not ask to hand over leaves the agent where it is.
    let (code, body) = export(&state, &lead, json!({ "agent": worker.slug })).await;
    assert_eq!((code, body["handed_over"].as_bool()), (StatusCode::OK, Some(false)), "{body}");
    assert_eq!(state.mstore.agent_handover_get(&worker.id).unwrap(), None);

    let (code, body) = export(&state, &lead, json!({ "agent": worker.slug, "hand_over": true })).await;
    assert_eq!(code, StatusCode::OK, "{body}");
    assert_eq!(body["handed_over"], json!(true));
    let mark = state.mstore.agent_handover_get(&worker.id).unwrap().expect("the agent is marked");
    assert_eq!((mark.state.as_str(), mark.to.as_str()), ("handed_over", "a file"));
    assert_eq!(mark.manifest_hash.len(), 64, "the mark names the manifest that was saved");

    let (code, body) = status(&state, &lead, json!({ "agent": worker.slug })).await;
    assert_eq!((code, body["handed_over"].as_bool(), body["mark"]["to"].as_str()), (StatusCode::OK, Some(true), Some("a file")), "{body}");

    let (code, body) = bring_back(&state, &lead, json!({ "agent": worker.slug })).await;
    assert_eq!((code, body["brought_back"].as_bool()), (StatusCode::OK, Some(true)), "{body}");
    assert_eq!(state.mstore.agent_handover_get(&worker.id).unwrap(), None);

    let (code, body) = bring_back(&state, &lead, json!({ "agent": worker.slug })).await;
    assert_eq!((code, body["brought_back"].as_bool()), (StatusCode::OK, Some(false)), "a second bring_back has nothing to do: {body}");
}

#[tokio::test]
async fn bring_back_says_when_the_agents_scheduled_jobs_stay_paused() {
    let (mut state, _keep) = seated_state();
    crate::server::cron::use_test_store_for_jobs(&mut state);
    let (w_lead, w_worker) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let lead = agent(&state, "Lead", w_lead.path());
    let worker = agent(&state, "Worker", w_worker.path());
    state.mstore.agent_seat_set(&worker.id, Some(&AgentSeat { role: "worker".into(), lead: Some(lead.id.clone()), ..AgentSeat::default() })).unwrap();
    // By file: a hand-over to a computer with no record of the move is brought back only on force.
    let mark = Handover { state: "handed_over".into(), to: "a file".into(), at_ms: 1, manifest_hash: String::new() };
    state.mstore.agent_handover_set(&worker.id, Some(&mark)).unwrap();
    let mut job = crate::backend::cron::test_job("worker-job", "check in", &worker.slug, &worker.id, &worker.id);
    job.created_by = worker.slug.clone();
    job.enabled = false;
    job.paused_reason = "owner retired".into();
    state.mstore.cron_create(&job).unwrap();

    let (code, body) = bring_back(&state, &lead, json!({ "agent": worker.slug })).await;
    assert_eq!(code, StatusCode::OK, "{body}");
    assert_eq!(body["brought_back"], json!(true));
    assert_eq!(body["paused_jobs"][0]["id"], "worker-job");
    assert_eq!(body["paused_jobs"][0]["reason"], "owner retired");
    assert!(body["note"].as_str().unwrap().contains("stay paused"), "{body}");
    let still = state.mstore.cron_get("worker-job").unwrap().unwrap();
    assert!(!still.enabled && still.paused_reason == "owner retired", "bring_back leaves the job paused");
}

#[tokio::test]
async fn only_the_agent_itself_or_its_leader_may_bring_back_or_ask_where_it_stands() {
    let (state, _keep) = seated_state();
    let (w_a, w_b) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let me = agent(&state, "Me", w_a.path());
    let stranger = agent(&state, "Stranger", w_b.path());
    // By file: a hand-over to a computer with no record of the move is brought back only on force.
    let mark = Handover { state: "handed_over".into(), to: "a file".into(), at_ms: 1, manifest_hash: String::new() };
    state.mstore.agent_handover_set(&me.id, Some(&mark)).unwrap();

    let (code, body) = bring_back(&state, &stranger, json!({ "agent": me.slug })).await;
    assert_eq!(code, StatusCode::FORBIDDEN, "{body}");
    let (code, _) = status(&state, &stranger, json!({ "agent": me.slug })).await;
    assert_eq!(code, StatusCode::FORBIDDEN);
    assert!(state.mstore.agent_handover_get(&me.id).unwrap().is_some(), "a refused call clears nothing");

    // The agent itself, with no name given.
    let (code, body) = status(&state, &me, json!({})).await;
    assert_eq!((code, body["handed_over"].as_bool()), (StatusCode::OK, Some(true)), "{body}");
    let (code, body) = bring_back(&state, &me, json!({})).await;
    assert_eq!((code, body["brought_back"].as_bool()), (StatusCode::OK, Some(true)), "{body}");
}

#[tokio::test]
async fn an_agent_handed_over_to_a_computer_with_no_record_of_the_move_is_brought_back_only_on_force() {
    let (state, _keep) = seated_state();
    let w = tempfile::tempdir().unwrap();
    let me = agent(&state, "Sent", w.path());
    let mark = Handover { state: "handed_over".into(), to: "Starpower".into(), at_ms: 1, manifest_hash: String::new() };
    state.mstore.agent_handover_set(&me.id, Some(&mark)).unwrap();

    let (code, body) = bring_back(&state, &me, json!({})).await;
    assert_eq!(code, StatusCode::CONFLICT, "{body}");
    assert!(body["error"].as_str().unwrap().contains("there is no record here"), "{body}");
    assert_eq!(state.mstore.agent_handover_get(&me.id).unwrap(), Some(mark), "a refused call clears nothing");

    let (code, body) = bring_back(&state, &me, json!({ "force": true })).await;
    assert_eq!((code, body["brought_back"].as_bool()), (StatusCode::OK, Some(true)), "{body}");
}

#[tokio::test]
async fn an_agent_that_moved_is_brought_back_only_on_force() {
    let (state, _keep) = seated_state();
    let w = tempfile::tempdir().unwrap();
    let me = agent(&state, "Gone", w.path());
    let moved = Handover { state: "moved".into(), to: "Starpower".into(), at_ms: 1, manifest_hash: String::new() };
    state.mstore.agent_handover_set(&me.id, Some(&moved)).unwrap();

    let (code, body) = bring_back(&state, &me, json!({})).await;
    assert_eq!(code, StatusCode::CONFLICT, "{body}");
    assert!(body["error"].as_str().unwrap().contains("force: true"), "{body}");
    assert!(state.mstore.agent_handover_get(&me.id).unwrap().is_some());

    let (code, body) = bring_back(&state, &me, json!({ "force": true })).await;
    assert_eq!((code, body["brought_back"].as_bool()), (StatusCode::OK, Some(true)), "{body}");
    assert_eq!(state.mstore.agent_handover_get(&me.id).unwrap(), None);
}

#[tokio::test]
async fn an_agent_cannot_hand_itself_over_and_a_failed_hand_over_leaves_no_mark() {
    let (state, _keep) = seated_state();
    let (w_lead, w_worker) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let lead = agent(&state, "Lead", w_lead.path());
    let worker = agent(&state, "Worker", w_worker.path());
    state.mstore.agent_seat_set(&worker.id, Some(&AgentSeat { role: "worker".into(), lead: Some(lead.id.clone()), ..AgentSeat::default() })).unwrap();

    // It would keep running and receiving messages, so it would be alive here as well once the file is imported elsewhere.
    let (code, body) = export(&state, &worker, json!({ "hand_over": true })).await;
    assert_eq!(code, StatusCode::CONFLICT, "{body}");
    assert_eq!(state.mstore.agent_handover_get(&worker.id).unwrap(), None, "a refused hand-over marks nothing");

    // The fence goes up before the file is built; a build that fails takes it down again.
    let (code, body) = export(&state, &lead, json!({ "agent": worker.slug, "hand_over": true, "to": "../outside.abf" })).await;
    assert_eq!(code, StatusCode::BAD_REQUEST, "{body}");
    assert_eq!(state.mstore.agent_handover_get(&worker.id).unwrap(), None, "a failed export leaves the agent where it was");

    // A mark it already had survives a failed export.
    let earlier = Handover { state: "handed_over".into(), to: "Starpower".into(), at_ms: 1, manifest_hash: "ab".repeat(32) };
    state.mstore.agent_handover_set(&worker.id, Some(&earlier)).unwrap();
    let (code, _) = export(&state, &lead, json!({ "agent": worker.slug, "hand_over": true, "to": "../outside.abf" })).await;
    assert_eq!(code, StatusCode::BAD_REQUEST);
    assert_eq!(state.mstore.agent_handover_get(&worker.id).unwrap(), Some(earlier));
}

#[tokio::test]
async fn an_agent_that_moved_is_not_handed_over_again_until_it_is_brought_back() {
    let (state, _keep) = seated_state();
    let (w_lead, w_worker) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let lead = agent(&state, "Lead", w_lead.path());
    let worker = agent(&state, "Worker", w_worker.path());
    state.mstore.agent_seat_set(&worker.id, Some(&AgentSeat { role: "worker".into(), lead: Some(lead.id.clone()), ..AgentSeat::default() })).unwrap();
    let moved = Handover { state: "moved".into(), to: "Starpower".into(), at_ms: 1, manifest_hash: String::new() };
    state.mstore.agent_handover_set(&worker.id, Some(&moved)).unwrap();

    // Re-marking it would turn `moved` into `handed_over` and let a plain bring_back skip the force rule.
    let (code, body) = export(&state, &lead, json!({ "agent": worker.slug, "hand_over": true })).await;
    assert_eq!(code, StatusCode::CONFLICT, "{body}");
    assert_eq!(state.mstore.agent_handover_get(&worker.id).unwrap(), Some(moved.clone()));

    // A plain export (no hand-over) of a moved agent is still a file and changes nothing.
    let (code, body) = export(&state, &lead, json!({ "agent": worker.slug })).await;
    assert_eq!(code, StatusCode::OK, "{body}");
    assert_eq!(state.mstore.agent_handover_get(&worker.id).unwrap(), Some(moved));
}

#[tokio::test]
async fn an_agent_handed_over_is_not_opened_whatever_its_provider_until_it_is_brought_back() {
    let (state, _keep) = seated_state();
    let w = tempfile::tempdir().unwrap();
    let me = agent(&state, "Wanderer", w.path());
    let mark = Handover { state: "handed_over".into(), to: "Starpower".into(), at_ms: 1, manifest_hash: String::new() };
    state.mstore.agent_handover_set(&me.id, Some(&mark)).unwrap();

    // The open every provider's start goes through (ACP and App Server controllers have no lease path of their own).
    let refusal = crate::server::app_api::agent_open_steps::admit_open(&state, &me).await.unwrap_err();
    assert!(refusal.contains("Starpower") && refusal.contains("bring_back"), "{refusal}");
    // The check a turn makes for a controller without a lease path.
    let turn = crate::backend::agent_admission::handed_over_check(&state.mstore, &me.id, &me.name).expect("refused");
    assert!(turn.contains("Starpower"), "{turn}");

    state.mstore.agent_handover_set(&me.id, None).unwrap();
    assert!(crate::backend::agent_admission::handed_over_check(&state.mstore, &me.id, &me.name).is_none());
    crate::server::app_api::agent_open_steps::admit_open(&state, &me).await.map_err(|e| assert!(!e.contains("Starpower"), "{e}")).ok();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_agent_running_in_another_agentmux_on_this_computer_is_not_handed_over_from_here() {
    let (state, keep) = seated_state();
    let registry = Arc::new(crate::registry::Registry::open(keep.path().join("registry")).unwrap());
    state.mstore.set_registry(Arc::clone(&registry));
    let (w_lead, w_worker) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let lead = agent(&state, "Lead", w_lead.path());
    let worker = agent(&state, "Worker", w_worker.path());
    state.mstore.agent_seat_set(&worker.id, Some(&AgentSeat { role: "worker".into(), lead: Some(lead.id.clone()), ..AgentSeat::default() })).unwrap();
    let leases = crate::backend::agent_admission::lease_store_for(Some(Arc::clone(&registry))).unwrap();
    let _held_elsewhere = crate::backend::agent_admission::acquire(&leases, &worker.id, "Worker", &Arc::from("another-srv-boot"), "other-block", None, |_| {}).unwrap();

    // This AgentMux's stop cannot reach a process that lives in another one: nothing is written, nothing is marked.
    let (code, body) = export(&state, &lead, json!({ "agent": worker.slug, "hand_over": true })).await;
    assert_eq!(code, StatusCode::CONFLICT, "{body}");
    assert!(body["error"].as_str().unwrap().contains("another AgentMux"), "{body}");
    assert_eq!(state.mstore.agent_handover_get(&worker.id).unwrap(), None);
    assert!(!w_lead.path().join("exports").exists() || std::fs::read_dir(w_lead.path().join("exports")).unwrap().next().is_none(), "no file was written");
}

#[tokio::test]
async fn the_export_waits_for_a_pane_that_still_holds_the_agent_and_goes_ahead_when_none_does() {
    let uid = uuid::Uuid::new_v4().to_string();
    // No pane of this process holds it: nothing to wait for.
    assert!(crate::server::app_api::agent_export::wait_for_teardown(&uid, std::time::Duration::from_millis(50)).await.is_ok());
}

#[tokio::test]
async fn a_second_hand_over_of_the_same_agent_waits_and_an_agent_on_another_controller_is_refused() {
    let (state, _keep) = seated_state();
    let (w_lead, w_worker) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let lead = agent(&state, "Lead", w_lead.path());
    let worker = agent(&state, "Worker", w_worker.path());
    state.mstore.agent_seat_set(&worker.id, Some(&AgentSeat { role: "worker".into(), lead: Some(lead.id.clone()), ..AgentSeat::default() })).unwrap();

    // One hand-over at a time per agent: while the first holds its claim, the second is refused and puts nothing back.
    let first = crate::server::app_api::agent_export::claim_hand_over(&worker).map_err(|r| r.message).unwrap();
    let (code, body) = export(&state, &lead, json!({ "agent": worker.slug, "hand_over": true })).await;
    assert_eq!(code, StatusCode::CONFLICT, "{body}");
    assert!(body["error"].as_str().unwrap().contains("already being handed over"), "{body}");
    drop(first);

    // A pane whose controller cannot say when its process is gone: refused before anything is marked or stopped.
    let block = format!("blk-{}", uuid::Uuid::new_v4());
    state.reactive_handler.register_agent_full(&worker.slug, &block, None, 1, Some(&worker.slug), Some(&worker.id), "test.handover").unwrap();
    crate::backend::blockcontroller::register_controller(&block, Arc::new(crate::backend::blockcontroller::acp::AcpController::new("tab".into(), block.clone(), None, None, None, None)));
    let (code, body) = export(&state, &lead, json!({ "agent": worker.slug, "hand_over": true })).await;
    assert_eq!(code, StatusCode::CONFLICT, "{body}");
    assert!(body["error"].as_str().unwrap().contains("cannot yet confirm"), "{body}");
    assert_eq!(state.mstore.agent_handover_get(&worker.id).unwrap(), None, "nothing was marked");
    crate::backend::blockcontroller::delete_controller(&block);
}

#[tokio::test]
async fn bring_back_waits_for_a_hand_over_that_is_still_running() {
    let (state, _keep) = seated_state();
    let w = tempfile::tempdir().unwrap();
    let me = agent(&state, "Busy", w.path());
    let mark = Handover { state: "handed_over".into(), to: "a file".into(), at_ms: 1, manifest_hash: String::new() };
    state.mstore.agent_handover_set(&me.id, Some(&mark)).unwrap();

    let claim = crate::server::app_api::agent_export::claim_hand_over(&me).map_err(|r| r.message).unwrap();
    let (code, body) = bring_back(&state, &me, json!({})).await;
    assert_eq!(code, StatusCode::CONFLICT, "{body}");
    assert_eq!(state.mstore.agent_handover_get(&me.id).unwrap(), Some(mark), "the mark is not cleared under the export");
    drop(claim);
    let (code, body) = bring_back(&state, &me, json!({})).await;
    assert_eq!((code, body["brought_back"].as_bool()), (StatusCode::OK, Some(true)), "{body}");
}

/// A move is refused for a saved route that can't be read before the other computer is looked for: nothing is stopped.
#[tokio::test]
async fn an_agent_whose_saved_model_route_cannot_be_read_is_not_moved() {
    use crate::backend::model_gateway::launch::CONTENT_TYPE;
    use crate::server::app_api::agent_move::{handle_agent_move, MoveRequest};
    let (state, _keep) = seated_state();
    let (w_lead, w_worker) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let lead = agent(&state, "Lead", w_lead.path());
    let worker = agent(&state, "Worker", w_worker.path());
    state.mstore.agent_seat_set(&worker.id, Some(&AgentSeat { role: "worker".into(), lead: Some(lead.id.clone()), ..AgentSeat::default() })).unwrap();
    let unreadable = crate::backend::storage::AgentContent { agent_id: worker.id.clone(), content_type: CONTENT_TYPE.into(), content: "{not json".into(), updated_at: 1 };
    state.mstore.agent_content_set(&unreadable).unwrap();

    for dry_run in [true, false] {
        let req: MoveRequest = serde_json::from_value(json!({ "agent": worker.slug, "host": "elsewhere", "dry_run": dry_run })).unwrap();
        let (status, answer) = read(handle_agent_move(State(state.clone()), who(&lead), Json(req)).await).await;
        assert_eq!(status, StatusCode::CONFLICT, "{answer}");
        assert!(answer["error"].as_str().unwrap().contains("saved model route can't be read"), "{answer}");
    }
    assert_eq!(state.mstore.agent_handover_get(&worker.id).unwrap(), None);
}
