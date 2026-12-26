// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! `Agents start`, `stop` and `detach` through their handlers.

use super::*;
use crate::backend::reactive::handler::get_global_handler;
use crate::sagas::park_agents_tests::{in_tab, seed_agent_block, seed_workspace, set_always_available};
use crate::server::tests::test_state;

/// Call a handler as the agent `caller` (none: a request with no agent token).
async fn call(state: &AppState, which: &str, caller: Option<&str>, agent: &str) -> (StatusCode, Value) {
    let caller = caller.map(|uid| Extension(Caller::Agent { uid: uid.to_string() }));
    let req: LifecycleRequest = serde_json::from_value(json!({ "agent": agent })).unwrap();
    let resp = match which {
        "start" => handle_agent_start(State(state.clone()), caller, Json(req)).await,
        "stop" => handle_agent_stop(State(state.clone()), caller, Json(req)).await,
        "delete" => handle_agent_delete(State(state.clone()), caller, Json(req)).await,
        _ => handle_agent_detach(State(state.clone()), caller, Json(req)).await,
    };
    let status = resp.status();
    let bytes = axum::body::to_bytes(resp.into_body(), usize::MAX).await.unwrap();
    (status, serde_json::from_slice(&bytes).unwrap_or(Value::Null))
}

fn audited(slug: &str) -> Vec<crate::backend::reactive::AuditLogEntry> {
    get_global_handler().get_audit_log(usize::MAX).into_iter().filter(|e| e.source_agent.as_deref() == Some(slug)).collect()
}

#[tokio::test]
async fn a_request_with_no_agent_token_is_refused_so_nothing_is_the_operators() {
    let state = test_state();
    for which in ["start", "stop", "detach", "delete"] {
        let (status, body) = call(&state, which, None, "anyone").await;
        assert_eq!(status, StatusCode::UNAUTHORIZED, "{which}");
        assert!(body["error"].as_str().unwrap().contains(&format!("Agents {which} acts as the calling agent")), "{body}");
    }
}

#[tokio::test]
async fn an_unknown_agent_and_an_empty_name_are_refused_and_audited() {
    let state = test_state();
    let (_ws, tabs) = seed_workspace(&state, 1).await;
    seed_agent_block(&state, &tabs[0], "lc-caller-a").await;
    let (status, _) = call(&state, "stop", Some("lc-caller-a"), "no-such-agent").await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let (status, body) = call(&state, "detach", Some("lc-caller-a"), "  ").await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    let refused = audited("lc-caller-a");
    assert!(refused.iter().any(|e| !e.success), "the refused attempt is recorded under the caller");
}

#[tokio::test]
async fn detach_parks_the_agents_block_whatever_the_setting_says_and_a_second_one_changes_nothing() {
    let state = test_state();
    let (_ws, tabs) = seed_workspace(&state, 1).await;
    let (target, _caller) = (
        seed_agent_block(&state, &tabs[0], "lc-target-b").await,
        seed_agent_block(&state, &tabs[0], "lc-caller-b").await,
    );
    set_always_available(&state, false);
    assert_eq!(in_tab(&state, &target).await.as_deref(), Some(tabs[0].as_str()));

    let (status, body) = call(&state, "detach", Some("lc-caller-b"), "lc-target-b").await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["detached"], true);
    assert_eq!(body["block_id"], target.as_str());
    assert_eq!(in_tab(&state, &target).await.as_deref(), Some(""), "parked: still a block, in no tab");
    assert!(state.mstore.get::<crate::backend::obj::Block>(&target).unwrap().is_some(), "the block was not deleted");
    let row = agent_runtime::list(&state, 1).into_iter().find(|r| r.agent_id == "lc-target-b").unwrap();
    assert_eq!(row.block_id.as_deref(), Some(target.as_str()), "a parked block is still the agent's block in the list");

    let (status, body) = call(&state, "detach", Some("lc-caller-b"), "lc-target-b").await;
    assert_eq!((status, body["detached"].clone()), (StatusCode::OK, json!(false)));
    assert!(body["note"].as_str().unwrap().contains("already detached"), "{body}");
    assert_eq!(audited("lc-caller-b").iter().filter(|e| e.success).count(), 2, "both calls are recorded");
}

/// A block with an agent's id that is not an agent pane cannot be parked: the detach refuses and closes nothing.
#[tokio::test]
async fn detach_refuses_a_block_it_cannot_park_and_leaves_it_alone() {
    let state = test_state();
    let (_ws, tabs) = seed_workspace(&state, 1).await;
    seed_agent_block(&state, &tabs[0], "lc-caller-g").await;
    let odd = crate::sagas::park_agents_tests::seed_block(&state, &tabs[0], json!({ "view": "term", "agentId": "lc-odd" })).await;
    let mut def: crate::backend::storage::AgentDefinition = serde_json::from_value(json!({
        "id": "lc-odd", "slug": "lc-odd", "name": "Odd", "icon": "robot", "provider": "claude",
        "description": "", "created_at": 1,
    }))
    .unwrap();
    state.mstore.agent_def_insert(&mut def).unwrap();
    let (status, body) = call(&state, "detach", Some("lc-caller-g"), "lc-odd").await;
    assert_eq!(status, StatusCode::CONFLICT, "{body}");
    assert!(body["error"].as_str().unwrap().contains("left as it is"), "{body}");
    assert_eq!(in_tab(&state, &odd).await.as_deref(), Some(tabs[0].as_str()), "still in its pane");
    assert!(state.mstore.get::<crate::backend::obj::Block>(&odd).unwrap().is_some());
}

#[tokio::test]
async fn detach_of_an_agent_with_no_block_says_how_to_run_it() {
    let state = test_state();
    let (_ws, tabs) = seed_workspace(&state, 1).await;
    seed_agent_block(&state, &tabs[0], "lc-caller-c").await;
    let mut def: crate::backend::storage::AgentDefinition = serde_json::from_value(json!({
        "id": "lc-blockless", "slug": "lc-blockless", "name": "Blockless", "icon": "robot", "provider": "claude",
        "description": "", "created_at": 1,
    }))
    .unwrap();
    state.mstore.agent_def_insert(&mut def).unwrap();
    let (status, body) = call(&state, "detach", Some("lc-caller-c"), "lc-blockless").await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{body}");
    assert!(body["error"].as_str().unwrap().contains("Agents start"), "{body}");
}

#[tokio::test]
async fn stop_refuses_your_own_agent_and_leaves_a_stopped_one_wanted_stopped() {
    let state = test_state();
    let (_ws, tabs) = seed_workspace(&state, 1).await;
    seed_agent_block(&state, &tabs[0], "lc-caller-d").await;
    let target = seed_agent_block(&state, &tabs[0], "lc-target-d").await;

    let (status, body) = call(&state, "stop", Some("lc-caller-d"), "lc-caller-d").await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert!(body["error"].as_str().unwrap().starts_with("SELF_STOP"), "{body}");

    // No process runs in the target's block in a test: already stopped, and recorded as wanted stopped.
    let (status, body) = call(&state, "stop", Some("lc-caller-d"), "lc-target-d").await;
    assert_eq!((status, body["stopped"].clone()), (StatusCode::OK, json!(false)), "{body}");
    let block = state.mstore.get::<crate::backend::obj::Block>(&target).unwrap().unwrap();
    assert_eq!(super::super::agent_attach::desired_of(&block).as_deref(), Some("stopped"));
}

/// A sender's sixth start in a minute is refused with the limit named, whatever the five before did.
#[tokio::test]
async fn the_sixth_start_in_a_minute_is_refused_naming_the_limit() {
    let state = test_state();
    let mut def: crate::backend::storage::AgentDefinition = serde_json::from_value(json!({
        "id": "lc-sleeper", "slug": "lc-sleeper", "name": "Sleeper", "icon": "robot", "provider": "claude",
        "description": "", "created_at": 1,
    }))
    .unwrap();
    state.mstore.agent_def_insert(&mut def).unwrap();
    let mut caller: crate::backend::storage::AgentDefinition = serde_json::from_value(json!({
        "id": "lc-caller-e", "slug": "lc-caller-e", "name": "Caller E", "icon": "robot", "provider": "claude",
        "description": "", "created_at": 1,
    }))
    .unwrap();
    state.mstore.agent_def_insert(&mut caller).unwrap();
    // The workspace has no tab, so each start fails after it was counted.
    for i in 0..5 {
        let (status, body) = call(&state, "start", Some("lc-caller-e"), "lc-sleeper").await;
        assert_ne!(status, StatusCode::TOO_MANY_REQUESTS, "start {i}: {body}");
    }
    let (status, body) = call(&state, "start", Some("lc-caller-e"), "lc-sleeper").await;
    assert_eq!(status, StatusCode::TOO_MANY_REQUESTS, "{body}");
    assert!(body["error"].as_str().unwrap().contains("5 per sender per minute"), "{body}");
    // Another sender is not held back by it.
    let mut other: crate::backend::storage::AgentDefinition = serde_json::from_value(json!({
        "id": "lc-caller-f", "slug": "lc-caller-f", "name": "Caller F", "icon": "robot", "provider": "claude",
        "description": "", "created_at": 1,
    }))
    .unwrap();
    state.mstore.agent_def_insert(&mut other).unwrap();
    let (status, _) = call(&state, "start", Some("lc-caller-f"), "lc-sleeper").await;
    assert_ne!(status, StatusCode::TOO_MANY_REQUESTS);
}

fn row_in(state: AgentRuntimeState, desired: agent_runtime::AgentDesiredState) -> AgentRuntime {
    AgentRuntime {
        agent_id: "a".into(),
        state,
        detail: None,
        resets_at: None,
        block_id: None,
        waiting_in: None,
        desired,
        name: "a".into(),
        provider: "claude".into(),
        icon: String::new(),
        color: None,
        blocked: None,
        runtime: crate::backend::runtime_adapter::RuntimeKind::Host,
        held_for_you: None,
        model_id: None,
        model_label: None,
        model_source: None,
        effort: None,
        pending_switch: None,
        definition_model_label: None,
        quiet_since_ms: None,
        handover: None,
    }
}

#[test]
fn a_start_has_nothing_to_do_only_when_a_process_runs_and_a_stop_did_not_end_it() {
    use agent_runtime::AgentDesiredState::{Running, Stopped};
    for (state, desired, running) in [
        (AgentRuntimeState::Stopped, Running, false),
        (AgentRuntimeState::Error, Running, false),
        (AgentRuntimeState::Idle, Running, true),
        (AgentRuntimeState::Working, Running, true),
        (AgentRuntimeState::WaitingOnUser, Running, true),
        (AgentRuntimeState::Limited, Running, true),
        (AgentRuntimeState::SignedOut, Running, true),
        // Stopped with `Agents stop`: a subprocess agent reads idle, and a start runs it.
        (AgentRuntimeState::Idle, Stopped, false),
        (AgentRuntimeState::Limited, Stopped, false),
        // A message ran it again without clearing the stop: a turn in flight is a process.
        (AgentRuntimeState::Working, Stopped, true),
        (AgentRuntimeState::WaitingOnUser, Stopped, true),
    ] {
        assert_eq!(is_running(&row_in(state, desired)), running, "{state:?} {desired:?}");
    }
}

#[test]
fn a_stop_has_something_to_stop_in_every_state_with_a_process_whatever_was_recorded() {
    use agent_runtime::AgentDesiredState::{Running, Stopped};
    for (state, desired, stoppable) in [
        (AgentRuntimeState::Stopped, Stopped, false),
        (AgentRuntimeState::Error, Stopped, false),
        (AgentRuntimeState::Working, Stopped, true),
        (AgentRuntimeState::Idle, Stopped, true),
        (AgentRuntimeState::Idle, Running, true),
    ] {
        assert_eq!(may_have_process(&row_in(state, desired)), stoppable, "{state:?} {desired:?}");
    }
}

#[tokio::test]
async fn only_itself_and_a_worker_it_opened_are_stopped_without_the_override_window() {
    let state = test_state();
    assert!(!needs_window(&state.mstore, "leader", "leader"));
    assert!(needs_window(&state.mstore, "leader", "stranger"), "another agent waits for the person");
    let mut worker: crate::backend::storage::AgentDefinition = serde_json::from_value(json!({
        "id": "worker-w", "slug": "worker-w", "name": "Worker W", "icon": "robot", "provider": "claude",
        "description": "", "created_at": 1,
    }))
    .unwrap();
    state.mstore.agent_def_insert(&mut worker).unwrap();
    state
        .mstore
        .agent_content_set(&crate::backend::storage::content::AgentContent {
            agent_id: "worker-w".to_string(),
            content_type: crate::server::app_api::agent_spawn::WORKER_OF_CONTENT.to_string(),
            content: json!({ "agent": "Leader", "id": "leader" }).to_string(),
            updated_at: 1,
        })
        .unwrap();
    assert!(!needs_window(&state.mstore, "leader", "worker-w"), "its own worker is its to end");
    assert!(needs_window(&state.mstore, "someone-else", "worker-w"), "another agent's worker is not");
}

/// A stopped agent with no pane, as `Agents create` leaves it: `maker` is who made it.
fn made_agent(state: &AppState, id: &str, maker: Option<(&str, &str)>) {
    made_agent_in(state, id, maker, "");
}

/// [`made_agent`] with the folder it works in.
fn made_agent_in(state: &AppState, id: &str, maker: Option<(&str, &str)>, working_directory: &str) {
    let mut def: crate::backend::storage::AgentDefinition = serde_json::from_value(json!({
        "id": id, "slug": id, "name": id, "icon": "robot", "provider": "claude", "description": "", "created_at": 1,
        "working_directory": working_directory,
    }))
    .unwrap();
    state.mstore.agent_def_insert(&mut def).unwrap();
    if let Some((content_type, maker_id)) = maker {
        state
            .mstore
            .agent_content_set(&crate::backend::storage::store::AgentContent {
                agent_id: id.to_string(),
                content_type: content_type.to_string(),
                content: json!({ "agent": "Maker", "id": maker_id }).to_string(),
                updated_at: 1,
            })
            .unwrap();
    }
}

fn exists(state: &AppState, id: &str) -> bool {
    state.mstore.agent_def_get(id).unwrap().is_some()
}

#[tokio::test]
async fn an_agent_deletes_a_stopped_agent_it_created_and_the_delete_is_recorded() {
    use crate::server::app_api::agent_spawn::{CREATED_BY_CONTENT, WORKER_OF_CONTENT};
    let state = test_state();
    let (_ws, tabs) = seed_workspace(&state, 1).await;
    seed_agent_block(&state, &tabs[0], "del-maker").await;
    made_agent(&state, "del-made", Some((CREATED_BY_CONTENT, "del-maker")));
    made_agent(&state, "del-worker", Some((WORKER_OF_CONTENT, "del-maker")));

    let (status, body) = call(&state, "delete", Some("del-maker"), "del-made").await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!((body["deleted"].clone(), body["agent_id"].clone()), (json!(true), json!("del-made")));
    assert!(!exists(&state, "del-made"));
    assert!(state.mstore.agent_content_get("del-made", CREATED_BY_CONTENT).unwrap().is_none(), "what belongs to it goes with it");

    // A worker it spawned is its to delete too.
    let (status, body) = call(&state, "delete", Some("del-maker"), "del-worker").await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert!(!exists(&state, "del-worker"));
    assert_eq!(audited("del-maker").iter().filter(|e| e.success).count(), 2, "both deletes are recorded under the caller");

    // Gone is gone: a second delete finds nothing.
    let (status, _) = call(&state, "delete", Some("del-maker"), "del-made").await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn an_agent_cannot_delete_one_it_did_not_make_or_itself() {
    use crate::server::app_api::agent_spawn::CREATED_BY_CONTENT;
    let state = test_state();
    let (_ws, tabs) = seed_workspace(&state, 1).await;
    seed_agent_block(&state, &tabs[0], "del-caller").await;
    made_agent(&state, "del-by-other", Some((CREATED_BY_CONTENT, "someone-else")));
    made_agent(&state, "del-by-operator", None);

    for target in ["del-by-other", "del-by-operator"] {
        let (status, body) = call(&state, "delete", Some("del-caller"), target).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{target}: {body}");
        assert!(body["error"].as_str().unwrap().starts_with("NOT_YOURS"), "{body}");
        assert!(exists(&state, target), "{target} is untouched");
    }
    let (status, body) = call(&state, "delete", Some("del-caller"), "del-caller").await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert!(body["error"].as_str().unwrap().starts_with("SELF_DELETE"), "{body}");
    assert!(exists(&state, "del-caller"));
    assert!(audited("del-caller").iter().all(|e| !e.success), "every refusal is recorded too");
}

#[tokio::test]
async fn a_stopped_agent_with_a_visible_pane_is_deleted_and_its_pane_closes() {
    use crate::server::app_api::agent_spawn::CREATED_BY_CONTENT;
    let state = test_state();
    let (_ws, tabs) = seed_workspace(&state, 1).await;
    seed_agent_block(&state, &tabs[0], "del-maker-b").await;
    let open = seed_agent_block(&state, &tabs[0], "del-open").await;
    state
        .mstore
        .agent_content_set(&crate::backend::storage::store::AgentContent {
            agent_id: "del-open".into(),
            content_type: CREATED_BY_CONTENT.into(),
            content: json!({ "agent": "Maker", "id": "del-maker-b" }).to_string(),
            updated_at: 1,
        })
        .unwrap();
    let (status, body) = call(&state, "delete", Some("del-maker-b"), "del-open").await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert!(!exists(&state, "del-open"));
    assert_eq!(in_tab(&state, &open).await, None, "the visible pane goes with the agent");
    assert!(state.mstore.get::<crate::backend::obj::Block>(&open).unwrap().is_none());
}

#[test]
fn who_made_an_agent_is_srvs_to_say_and_a_fork_does_not_inherit_it() {
    use crate::server::app_api::agent_spawn::{client_may_write_content, written_only_by_srv, CREATED_BY_CONTENT, WORKER_OF_CONTENT};
    for content_type in [CREATED_BY_CONTENT, WORKER_OF_CONTENT] {
        assert!(written_only_by_srv(content_type), "{content_type}");
        assert!(client_may_write_content(content_type).is_err(), "{content_type}: a client cannot claim to have made an agent");
    }
    assert!(!written_only_by_srv("instructions") && client_may_write_content("instructions").is_ok());
}

#[tokio::test]
async fn deleting_an_agent_keeps_its_workspace_folder_and_says_so() {
    use crate::server::app_api::agent_spawn::CREATED_BY_CONTENT;
    let state = test_state();
    let (_ws, tabs) = seed_workspace(&state, 1).await;
    seed_agent_block(&state, &tabs[0], "kept-maker").await;
    let folder = tempfile::tempdir().unwrap();
    std::fs::write(folder.path().join("unpushed.txt"), "work that was never pushed").unwrap();
    made_agent_in(&state, "kept-made", Some((CREATED_BY_CONTENT, "kept-maker")), &folder.path().to_string_lossy());

    let (status, body) = call(&state, "delete", Some("kept-maker"), "kept-made").await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["deleted"], json!(true));
    assert_eq!(body["workspace_kept"], json!(true), "{body}");
    let shown = folder.path().to_string_lossy().replace('\\', "/");
    assert_eq!(body["workspace"], json!(shown));
    let note = body["note"].as_str().unwrap();
    assert!(note.contains("is kept") && note.contains(&shown), "{note}");
    assert!(!note.contains("same name"), "a folder of its own is not the next agent's: {note}");
    let default = delete_answer("kept-made", "kept-made", Some((folder.path().to_path_buf(), true)));
    assert!(default["note"].as_str().unwrap().contains("same name uses it again"), "{default}");
    assert!(folder.path().join("unpushed.txt").exists(), "the folder and what is in it are untouched");
}

#[tokio::test]
async fn deleting_an_agent_with_no_workspace_folder_does_not_claim_one_is_kept() {
    use crate::server::app_api::agent_spawn::CREATED_BY_CONTENT;
    let state = test_state();
    let (_ws, tabs) = seed_workspace(&state, 1).await;
    seed_agent_block(&state, &tabs[0], "nofolder-maker").await;
    let missing = tempfile::tempdir().unwrap().path().join("never-made");
    made_agent_in(&state, "nofolder-made", Some((CREATED_BY_CONTENT, "nofolder-maker")), &missing.to_string_lossy());

    let (status, body) = call(&state, "delete", Some("nofolder-maker"), "nofolder-made").await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["workspace_kept"], json!(false), "{body}");
    assert!(body.get("workspace").is_none(), "{body}");
    assert!(!body["note"].as_str().unwrap().contains("kept"), "{body}");
}
