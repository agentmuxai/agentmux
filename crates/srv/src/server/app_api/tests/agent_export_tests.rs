// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! `Agents export` (`POST /api/v1/agent/export`), through the handler.

use super::*;
use crate::backend::agent_archive::{ArchiveReader, Limits, SignatureState};
use crate::backend::reactive::handler::get_global_handler;
use crate::backend::storage::agents::test_agent_def;
use crate::backend::storage::AgentDefinition;
use crate::registry::{AgentSeat, DefinitionStore};
use crate::server::tests::test_state;
use std::sync::Arc;

fn seated_state() -> (AppState, tempfile::TempDir) {
    let state = test_state();
    let dir = tempfile::tempdir().unwrap();
    state.mstore.set_def_registry(Arc::new(DefinitionStore::open(dir.path().join("definitions")).unwrap()));
    (state, dir)
}

fn agent(state: &AppState, name: &str, agent_type: &str, workdir: &std::path::Path) -> AgentDefinition {
    let id = uuid::Uuid::new_v4().to_string();
    let mut def = test_agent_def(&id, name, "claude", agent_type, 1, "");
    def.working_directory = workdir.to_string_lossy().to_string();
    state.mstore.agent_def_insert(&mut def).unwrap();
    state.mstore.agent_def_get(&id).unwrap().unwrap()
}

async fn call(state: &AppState, caller: Option<&AgentDefinition>, body: Value) -> (StatusCode, Value) {
    let caller = caller.map(|d| Extension(Caller::Agent { uid: d.id.clone() }));
    let req: ExportRequest = serde_json::from_value(body).unwrap();
    let resp = handle_agent_export(State(state.clone()), caller, Json(req)).await;
    let status = resp.status();
    let bytes = axum::body::to_bytes(resp.into_body(), usize::MAX).await.unwrap();
    (status, serde_json::from_slice(&bytes).unwrap_or(Value::Null))
}

fn audited(by: &AgentDefinition) -> Vec<crate::backend::reactive::AuditLogEntry> {
    get_global_handler().get_audit_log(usize::MAX).into_iter().filter(|e| e.source_agent.as_deref() == Some(by.slug.as_str())).collect()
}

#[tokio::test]
async fn an_agent_saves_itself_under_its_own_folder_and_the_file_reads_back() {
    let (state, _keep) = seated_state();
    let work = tempfile::tempdir().unwrap();
    let me = agent(&state, "Exporter", "host", work.path());
    state.id_store.agent_native_memory_upsert(&me.id, "notes.md", "remember", None, "", 8, 1).unwrap();

    let (status, body) = call(&state, Some(&me), json!({})).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let path = std::path::PathBuf::from(body["path"].as_str().unwrap());
    let root = plain(work.path().canonicalize().unwrap());
    assert!(path.starts_with(&root), "{path:?} is not under {root:?}");
    assert_eq!(path.extension().and_then(|e| e.to_str()), Some("abf"));
    assert_eq!(body["memory_files"], json!(1));
    assert!(body["not_in_it"].as_str().unwrap().contains("history is carried as it is"));

    let mut r = ArchiveReader::open(std::fs::File::open(&path).unwrap(), Limits::default()).unwrap();
    r.verify_all().unwrap();
    assert_eq!(r.manifest().agent.uid, me.id);
    assert_eq!(r.read_part_bytes("memory/notes.md", 1 << 20).unwrap(), b"remember");
    assert_eq!(body["signed"].as_bool().unwrap(), matches!(r.signature(), SignatureState::Valid { .. }));
    assert!(audited(&me).iter().any(|e| e.success), "{:?}", audited(&me));

    // A second export to the same name is refused, and the file is untouched.
    let (status, body) = call(&state, Some(&me), json!({ "to": path.to_string_lossy() })).await;
    assert_eq!(status, StatusCode::CONFLICT, "{body}");
}

#[tokio::test]
async fn only_the_agent_itself_or_its_leader_may_export_and_nothing_is_written_otherwise() {
    let (state, _keep) = seated_state();
    let (w_me, w_other, w_worker) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let me = agent(&state, "Lead", "host", w_me.path());
    let stranger = agent(&state, "Stranger", "host", w_other.path());
    let worker = agent(&state, "Worker", "host", w_worker.path());
    state.mstore.agent_seat_set(&worker.id, Some(&AgentSeat { role: "worker".into(), lead: Some(me.id.clone()), ..AgentSeat::default() })).unwrap();

    // Not itself, not its leader.
    let (status, body) = call(&state, Some(&stranger), json!({ "agent": worker.slug })).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
    assert!(body["error"].as_str().unwrap().contains("its own visibility setting"), "{body}");
    assert!(!w_other.path().join("exports").exists(), "nothing was written");
    assert!(audited(&stranger).iter().any(|e| !e.success));

    // Its leader.
    let (status, body) = call(&state, Some(&me), json!({ "agent": worker.slug, "include": ["history"] })).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["memory_files"], json!(0));

    // No agent token at all.
    let (status, _) = call(&state, None, json!({ "agent": worker.slug })).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn a_container_agent_exports_into_its_working_folder_by_the_names_its_container_gives_and_a_path_outside_it_is_refused() {
    let (state, _keep) = seated_state();
    let work = tempfile::tempdir().unwrap();
    let boxed = agent(&state, "Boxed", "container", work.path());
    // The file is under its working folder on the host, and the answer names it as the container sees it.
    let (status, body) = call(&state, Some(&boxed), json!({})).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert!(body["path"].as_str().unwrap().starts_with("/workspace/exports/"), "{body}");
    assert_eq!(std::fs::read_dir(work.path().join("exports")).unwrap().count(), 1);
    let (status, body) = call(&state, Some(&boxed), json!({ "to": "/etc/passwd.abf" })).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");

    let me = agent(&state, "Native", "host", work.path());
    for to in ["../escape.abf", "notes.txt"] {
        let (status, body) = call(&state, Some(&me), json!({ "to": to })).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{to}: {body}");
    }
    let (status, _) = call(&state, Some(&me), json!({ "include": ["workspace"] })).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn the_archive_of_a_move_is_written_where_it_is_told_and_never_in_an_agents_folder_and_a_plain_export_stays_where_it_was() {
    let (state, _keep) = seated_state();
    let work = tempfile::tempdir().unwrap();
    let kept = tempfile::tempdir().unwrap();
    let kept_dir = kept.path().join("move-archives");
    let me = agent(&state, "Mover", "host", work.path());
    state.id_store.agent_native_memory_upsert(&me.id, "notes.md", "remember", None, "", 8, 1).unwrap();

    let (file, _report, bytes) = write_archive(&state, &me, &me, None, (true, true, false), Some(&kept_dir), None).await.unwrap();
    assert!(file.starts_with(&kept_dir) && bytes > 0, "{file:?}");
    assert!(!work.path().join("exports").exists(), "nothing was written under the agent's working folder");
    ArchiveReader::open(std::fs::File::open(&file).unwrap(), Limits::default()).unwrap().verify_all().unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(std::fs::metadata(&kept_dir).unwrap().permissions().mode() & 0o777, 0o700, "the folder is for the owner alone");
        assert_eq!(std::fs::metadata(&file).unwrap().permissions().mode() & 0o777, 0o600, "and so is the file");
    }

    // An export the agent or its leader asked for is written where it always was, and not in the move's folder.
    let (plain_file, _, _) = write_archive(&state, &me, &me, None, (true, true, true), None, None).await.unwrap();
    assert!(plain_file.starts_with(plain(work.path().canonicalize().unwrap())), "{plain_file:?}");
    assert_eq!(std::fs::read_dir(&kept_dir).unwrap().count(), 1, "the plain export is not in the move's folder");
}

#[test]
fn only_a_move_asks_for_its_archive_to_be_kept_in_the_data_folder() {
    assert!(ExportRequest::for_move("someone", "narko").kept_by_move);
    // No caller of the tool can set it, whatever the body says.
    let body: ExportRequest = serde_json::from_value(json!({ "agent": "someone", "hand_over": true, "kept_by_move": true })).unwrap();
    assert!(!body.kept_by_move);
}

/// A copy made while the saved route can't be read would arrive with none, on its harness's own sign-in: no file is
/// written and no agent is handed over.
#[tokio::test]
async fn an_agent_whose_saved_model_route_cannot_be_read_is_not_exported() {
    use crate::backend::model_gateway::launch::CONTENT_TYPE;
    let (state, _keep) = seated_state();
    let (w_lead, w_worker) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let lead = agent(&state, "Lead", "host", w_lead.path());
    let worker = agent(&state, "Worker", "host", w_worker.path());
    state.mstore.agent_seat_set(&worker.id, Some(&AgentSeat { role: "worker".into(), lead: Some(lead.id.clone()), ..AgentSeat::default() })).unwrap();
    let unreadable = crate::backend::storage::AgentContent { agent_id: worker.id.clone(), content_type: CONTENT_TYPE.into(), content: "{not json".into(), updated_at: 1 };
    state.mstore.agent_content_set(&unreadable).unwrap();

    for body in [json!({ "agent": worker.slug }), json!({ "agent": worker.slug, "hand_over": true })] {
        let (status, answer) = call(&state, Some(&lead), body).await;
        assert_eq!(status, StatusCode::CONFLICT, "{answer}");
        assert!(answer["error"].as_str().unwrap().contains("saved model route can't be read"), "{answer}");
    }
    assert!(!w_lead.path().join("exports").exists(), "nothing was written");
    assert_eq!(state.mstore.agent_handover_get(&worker.id).unwrap(), None);
}
