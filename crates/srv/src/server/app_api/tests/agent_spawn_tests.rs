// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! `Agents` `spawn` (SPEC_AGENT_WORKERS_2026_10_15.md §3.1, §3.5, §5).

use super::*;
use crate::backend::spawn_env::run_account::note_run_account;
use crate::backend::storage::agents::test_agent_def;
use crate::server::agent_handlers::AccountLink;
use crate::server::tests::{dispatch_apply, test_state};
use agentmux_common::api_types::{ContainerAsk, CreateAgentRequest, SpawnWorkerSpec, UiAutomationAuth};
use agentmux_common::ipc::{Command, Event};

/// The person has a window open and presses Stop it on every card for `block_id`: what the
/// pane's notice becomes when they don't want the start. Without a window nobody can stop it.
async fn person_stops_it(state: &AppState, block_id: &str) {
    *state.host_ipc.lock().await = Some(crate::server::HostIpc { port: 1, token: "t".into() });
    let (state, block_id) = (state.clone(), block_id.to_string());
    tokio::spawn(async move {
        loop {
            for card in crate::sagas::agent_notice::pending().into_iter().filter(|c| c.block_id == block_id) {
                let _ = crate::sagas::agent_notice::decide(&state, &card.id, "veto");
            }
            tokio::time::sleep(std::time::Duration::from_millis(5)).await;
        }
    });
}

async fn new_tab(state: &AppState) -> String {
    let ws_id = dispatch_apply(state, Command::CreateWorkspace { name: "w".into() })
        .await
        .iter()
        .find_map(|e| match e {
            Event::WorkspaceCreated { workspace_id, .. } => Some(workspace_id.clone()),
            _ => None,
        })
        .unwrap();
    dispatch_apply(state, Command::CreateTab { workspace_id: ws_id, name: "t".into() })
        .await
        .iter()
        .find_map(|e| match e {
            Event::TabCreated { tab_id, .. } => Some(tab_id.clone()),
            _ => None,
        })
        .unwrap()
}

async fn new_block(state: &AppState, tab_id: &str, meta: serde_json::Value) -> String {
    dispatch_apply(state, Command::CreateBlock { tab_id: tab_id.to_string(), meta })
        .await
        .iter()
        .find_map(|e| match e {
            Event::BlockCreated { block_id, .. } => Some(block_id.clone()),
            _ => None,
        })
        .unwrap()
}

/// A leader: a definition in My Agents, open in a pane of a tab, registered
/// under its routing id. `pane_meta` adds to the pane's meta.
async fn seed_leader(state: &AppState, provider: &str, agent_type: &str, pane_meta: serde_json::Value) -> (AgentDefinition, String, String) {
    let id = uuid::Uuid::new_v4().to_string();
    let mut def = test_agent_def(&id, &format!("Lead {}", &id[..8]), provider, agent_type, 1, "");
    state.mstore.agent_def_insert(&mut def).unwrap();
    let tab_id = new_tab(state).await;
    let mut meta = json!({ "view": "agent", "agentId": def.id });
    for (k, v) in pane_meta.as_object().cloned().unwrap_or_default() {
        meta[k] = v;
    }
    let block_id = new_block(state, &tab_id, meta).await;
    state.reactive_handler.register_agent(&def.slug, &block_id, Some(&tab_id)).unwrap();
    // It runs on a signed-in account of its own.
    let own = leader_account(&def);
    state.id_store.identity_upsert(&own).unwrap();
    state.identity_store.agent_identity_link(&def.id, &own.id, provider).unwrap();
    (def, tab_id, block_id)
}

fn account(id: &str, email: &str, status: &str) -> IdentityAccount {
    IdentityAccount {
        id: id.to_string(),
        name: "claude-oauth".to_string(),
        provider: "claude".to_string(),
        kind: "oauth".to_string(),
        display_name: String::new(),
        secret_ref: crate::backend::storage::identities::SecretRef::OAuthConfigDir { dir: format!("/tmp/{id}") },
        context: json!({ "email": email }),
        status: status.to_string(),
        created_at: 0,
        updated_at: 0,
    }
}

/// The account `seed_leader` gives a leader.
fn leader_account(def: &AgentDefinition) -> IdentityAccount {
    account(&format!("acct-{}", def.id), &format!("{}@example.com", def.slug), "valid")
}

fn account_of(a: &IdentityAccount) -> WorkerAccount {
    WorkerAccount { id: a.id.clone(), label: account_label(a), provider: "claude".to_string(), note: None }
}

/// A fresh `UiAutomationAuth` for `agent_id`, signed with its own key, as
/// `agentmux-mcp`'s `sign_ui_automation_auth` signs it.
fn sign_auth(state: &AppState, agent_id: &str) -> UiAutomationAuth {
    let key = state.mstore.agent_jekt_key_ensure(agent_id).unwrap();
    let ts_secs = agentmux_common::time::now_secs();
    let sig = agentmux_common::jekt_sign::sign_jekt(&key, "ui-automation-identity", agent_id, "__srv__", ts_secs, "");
    UiAutomationAuth { agent_id: agent_id.to_string(), ts_secs, sig }
}

fn request(auth: UiAutomationAuth, brief: &str) -> SpawnAgentRequest {
    SpawnAgentRequest {
        auth,
        name: Some("Lead 4".into()),
        model: Some("sonnet".into()),
        effort: None,
        account: None,
        brief: brief.into(),
        container: Default::default(),
        route: Default::default(),
        pane: false,
        user_instruction: String::new(),
    }
}

async fn spawn(state: &AppState, req: SpawnAgentRequest) -> (StatusCode, serde_json::Value) {
    let resp = handle_agent_spawn(State(state.clone()), None, Json(req)).await;
    let status = resp.status();
    let body = axum::body::to_bytes(resp.into_body(), usize::MAX).await.unwrap();
    (status, serde_json::from_slice(&body).unwrap_or_default())
}

fn definitions(state: &AppState) -> usize {
    state.mstore.agent_def_list().unwrap().len()
}

#[test]
fn a_worker_runs_on_the_model_asked_for_with_the_rest_of_the_leaders_runtime() {
    let leader = r#"{"permissionMode":"bypass","model":"opus","effort":"high"}"#;
    let rt = worker_runtime("claude", leader, Some("sonnet"), None).unwrap();
    assert_eq!(rt.model.as_deref(), Some("sonnet"));
    assert_eq!(rt.effort.as_deref(), Some("high"), "the leader's effort");
    let stored: serde_json::Value = serde_json::from_str(&rt.stored).unwrap();
    assert_eq!(stored, json!({ "permissionMode": "bypass", "model": "sonnet", "effort": "high" }));

    let same = worker_runtime("claude", leader, None, Some("medium")).unwrap();
    assert_eq!((same.model.as_deref(), same.effort.as_deref()), (Some("opus"), Some("medium")), "left out: the leader's model");
    assert_eq!(worker_runtime("claude", "", None, None).unwrap(), WorkerRuntime::default(), "nothing to remember");
}

#[test]
fn a_model_or_effort_a_launch_would_drop_is_refused() {
    let e = worker_runtime("claude", "", Some("gpt-5"), None).unwrap_err();
    assert!(e.starts_with("unknown model \"gpt-5\""), "{e}");
    let e = worker_runtime("claude", "", Some("sonnet"), Some("extreme")).unwrap_err();
    assert!(e.starts_with("unknown effort \"extreme\""), "{e}");
    // Only Claude's runtime is remembered across a launch (agent_runtime.rs).
    let e = worker_runtime("codex", "", Some("gpt-5.5"), None).unwrap_err();
    assert!(e.contains("only for a Claude worker"), "{e}");
    assert_eq!(worker_runtime("codex", "", None, None).unwrap(), WorkerRuntime::default());
}

#[tokio::test]
async fn live_workers_are_the_panes_in_a_tab_the_leader_coaches() {
    let state = test_state();
    let tab = new_tab(&state).await;
    let mark = |id: &str| json!({ "view": "agent", COACHED_BY_META_KEY: { "agent": "Lead", "id": id, "block_id": "b" } });
    new_block(&state, &tab, mark("lead-1")).await;
    new_block(&state, &tab, mark("lead-1")).await;
    new_block(&state, &tab, mark("lead-2")).await;
    new_block(&state, &tab, json!({ "view": "agent" })).await;
    assert_eq!(live_workers_of(&state.mstore, "lead-1"), 2);
    assert_eq!(live_workers_of(&state.mstore, "lead-2"), 1);
    assert_eq!(live_workers_of(&state.mstore, "lead-3"), 0);
}

#[tokio::test]
async fn a_call_without_a_verified_agent_is_refused() {
    let state = test_state();
    let (def, _, _) = seed_leader(&state, "claude", "host", json!({})).await;
    let mut auth = sign_auth(&state, &def.slug);
    auth.sig = "forged".into();
    let before = definitions(&state);
    let (status, body) = spawn(&state, request(auth, "implement the spec")).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED, "{body}");
    assert_eq!(definitions(&state), before);
}

#[tokio::test]
async fn a_worker_cannot_start_workers_of_its_own() {
    let state = test_state();
    let coached = json!({ COACHED_BY_META_KEY: { "agent": "Boss", "id": "boss-def", "block_id": "boss-pane" } });
    let (def, _, _) = seed_leader(&state, "claude", "host", coached).await;
    let before = definitions(&state);
    let (status, body) = spawn(&state, request(sign_auth(&state, &def.slug), "implement the spec")).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
    assert!(body["error"].as_str().unwrap().starts_with("WORKER_CANNOT_SPAWN"), "{body}");
    assert_eq!(definitions(&state), before);
}

/// A container leader spawns as a host leader does: it reaches the person's notice (here they stop it, so nothing is
/// created), and the worker it would get is a container agent with the leader's image and its own container and
/// workspace.
#[tokio::test]
async fn a_container_leader_gets_a_container_worker() {
    let state = test_state();
    let (mut def, _, block_id) = seed_leader(&state, "claude", "container", json!({})).await;
    def.container_image = "agentmux/dev:1".to_string();
    def.container_name = "lead-container".to_string();
    state.mstore.agent_def_update(&mut def).unwrap();
    assert!(leader_at(&state, block_id.clone()).is_ok(), "a container agent may lead");

    person_stops_it(&state, &block_id).await;
    let before = definitions(&state);
    let (status, body) = spawn(&state, request(sign_auth(&state, &def.slug), "implement the spec")).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
    assert!(body["error"].as_str().unwrap().starts_with("NOT_ALLOWED"), "the user's prompt, as for a host leader: {body}");
    assert_eq!(definitions(&state), before);

    let worker = crate::server::agent_handlers::copy_definition(&state.mstore, &state.id_store, &state.identity_store, &def.id, "Lead Helper", false).unwrap();
    assert_eq!(worker.agent_type, "container");
    assert_eq!(worker.container_image, "agentmux/dev:1", "the leader's image");
    assert!(worker.container_name.is_empty(), "its own container, made when it starts");
    assert!(worker.working_directory.is_empty(), "its own workspace");
    assert_ne!(worker.id, def.id);
}

#[tokio::test]
async fn a_fork_needs_a_brief_and_a_known_model() {
    let state = test_state();
    let (def, _, _) = seed_leader(&state, "claude", "host", json!({})).await;
    let (status, body) = spawn(&state, request(sign_auth(&state, &def.slug), "  ")).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    assert!(body["error"].as_str().unwrap().contains("a brief is required"), "{body}");
    let mut req = request(sign_auth(&state, &def.slug), "implement the spec");
    req.model = Some("gpt-5".into());
    let (status, body) = spawn(&state, req).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    assert!(body["error"].as_str().unwrap().contains("unknown model"), "{body}");
}

#[tokio::test]
async fn a_leader_with_the_most_workers_open_is_refused_one_more() {
    let state = test_state();
    let (def, tab, _) = seed_leader(&state, "claude", "host", json!({})).await;
    for _ in 0..MAX_LIVE_WORKERS {
        new_block(&state, &tab, json!({ "view": "agent", COACHED_BY_META_KEY: { "agent": def.name, "id": def.id, "block_id": "x" } })).await;
    }
    let before = definitions(&state);
    let (status, body) = spawn(&state, request(sign_auth(&state, &def.slug), "implement the spec")).await;
    assert_eq!(status, StatusCode::CONFLICT, "{body}");
    assert!(body["error"].as_str().unwrap().starts_with("TOO_MANY_WORKERS"), "{body}");
    assert_eq!(definitions(&state), before);
}

/// Parallel forks don't each see room for one more: a fork waits while
/// another of the same leader's is under way (here, the lock held as that
/// one would hold it) and counts the worker it opened.
#[tokio::test]
async fn a_fork_waits_for_the_leaders_fork_under_way_and_counts_its_worker() {
    let state = test_state();
    let (def, tab, _) = seed_leader(&state, "claude", "host", json!({})).await;
    let worker = || json!({ "view": "agent", COACHED_BY_META_KEY: { "agent": def.name, "id": def.id, "block_id": "x" } });
    for _ in 1..MAX_LIVE_WORKERS {
        new_block(&state, &tab, worker()).await;
    }
    let lock = leader_lock(&def.id);
    let under_way = lock.lock().await;
    let second = tokio::spawn({
        let (state, req) = (state.clone(), request(sign_auth(&state, &def.slug), "implement the spec"));
        async move { spawn(&state, req).await }
    });
    tokio::time::sleep(std::time::Duration::from_millis(200)).await;
    assert!(!second.is_finished(), "waits for the fork under way");
    new_block(&state, &tab, worker()).await; // the one under way opens its worker
    drop(under_way);
    let (status, body) = second.await.unwrap();
    assert_eq!(status, StatusCode::CONFLICT, "{body}");
    assert!(body["error"].as_str().unwrap().starts_with("TOO_MANY_WORKERS"), "{body}");
}

/// A turn the user didn't start (here: no controller can say who did) shows the person a card; when they
/// stop it, nothing is created and the agent is told so.
#[tokio::test]
async fn when_the_person_stops_it_nothing_is_created() {
    let state = test_state();
    let (def, _, block_id) = seed_leader(&state, "claude", "host", json!({})).await;
    person_stops_it(&state, &block_id).await;
    let before = definitions(&state);
    let (status, body) = spawn(&state, request(sign_auth(&state, &def.slug), "implement the spec")).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
    assert_eq!(body["error"], "NOT_ALLOWED: the user stopped it, so nothing was started");
    assert_eq!(definitions(&state), before);
}

/// With no window connected nobody could stop it, so it is not held up: whatever happens next, the
/// refusal is not a missing go-ahead.
#[tokio::test]
async fn with_no_window_to_stop_it_the_start_is_not_held_up() {
    let state = test_state();
    let (def, _, _) = seed_leader(&state, "claude", "host", json!({})).await;
    // A start that is held up goes ahead as well, once its countdown of 30 seconds is over.
    let start = spawn(&state, request(sign_auth(&state, &def.slug), "implement the spec"));
    let (_, body) = tokio::time::timeout(std::time::Duration::from_secs(15), start).await.expect("the start waited for somebody to stop it");
    assert!(!body["error"].as_str().unwrap_or_default().starts_with("NOT_ALLOWED"), "{body}");
}

/// A leader the person has said Always to is not shown a card, even with a window open to stop it.
#[tokio::test]
async fn an_always_leader_is_not_asked_again() {
    let state = test_state();
    let (def, _, block_id) = seed_leader(&state, "claude", "host", json!({})).await;
    person_stops_it(&state, &block_id).await;
    crate::backend::agent_grants::allow(crate::backend::agent_grants::Topic::Spawn, &def.id).unwrap();
    let (_, body) = spawn(&state, request(sign_auth(&state, &def.slug), "implement the spec")).await;
    assert!(!body["error"].as_str().unwrap_or_default().starts_with("NOT_ALLOWED"), "{body}");
    crate::backend::agent_grants::revoke(crate::backend::agent_grants::Topic::Spawn, &def.id).unwrap();
}

/// A leader the person stops while the card counts down (its pane stays open) has nothing to start it for.
#[tokio::test]
async fn a_leader_that_is_stopped_while_the_card_counts_starts_nothing() {
    let state = test_state();
    let (def, _, block_id) = seed_leader(&state, "claude", "host", json!({})).await;
    *state.host_ipc.lock().await = Some(crate::server::HostIpc { port: 1, token: "t".into() });
    let before = definitions(&state);
    let auth = sign_auth(&state, &def.slug);
    let task = {
        let state = state.clone();
        tokio::spawn(async move { spawn(&state, request(auth, "implement the spec")).await })
    };
    for _ in 0..400 {
        if crate::sagas::agent_notice::pending().iter().any(|c| c.block_id == block_id) {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(5)).await;
    }
    super::super::agent_attach::set_desired(&state, &block_id, super::super::agent_attach::DESIRED_STOPPED);
    let (status, body) = task.await.unwrap();
    assert_eq!(status, StatusCode::CONFLICT, "{body}");
    assert!(body["error"].as_str().unwrap().starts_with("NOT_AN_AGENT_PANE"), "{body}");
    assert_eq!(definitions(&state), before);
}

/// A leader whose pane is closed while the card counts down has nothing to start it for.
#[tokio::test]
async fn a_leader_that_closes_while_the_card_counts_starts_nothing() {
    let state = test_state();
    let (def, tab_id, block_id) = seed_leader(&state, "claude", "host", json!({})).await;
    *state.host_ipc.lock().await = Some(crate::server::HostIpc { port: 1, token: "t".into() });
    let before = definitions(&state);
    let auth = sign_auth(&state, &def.slug);
    let task = {
        let state = state.clone();
        tokio::spawn(async move { spawn(&state, request(auth, "implement the spec")).await })
    };
    for _ in 0..400 {
        if crate::sagas::agent_notice::pending().iter().any(|c| c.block_id == block_id) {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(5)).await;
    }
    crate::sagas::delete_block::run(&state, tab_id, block_id).await.unwrap();
    let (status, body) = task.await.unwrap();
    assert_eq!(status, StatusCode::CONFLICT, "{body}");
    assert!(body["error"].as_str().unwrap().starts_with("NOT_AN_AGENT_PANE"), "{body}");
    assert_eq!(definitions(&state), before);
}

/// A fork that doesn't open is deleted again (here: the leader's provider is
/// one `agent.open` doesn't know).
#[tokio::test]
async fn a_worker_that_does_not_open_leaves_no_definition_behind() {
    let state = test_state();
    let (def, tab, block_id) = seed_leader(&state, "no-such-cli", "host", json!({})).await;
    let own = account_of(&leader_account(&def));
    let leader = Leader { block_id, def };
    let before = definitions(&state);
    let err = launch(&state, &leader, "Lead 4", &tab, &WorkerRuntime::default(), &own, None).await.unwrap_err();
    assert_eq!(err.status, StatusCode::INTERNAL_SERVER_ERROR);
    assert!(err.message.starts_with("the worker couldn't be opened, and was removed"), "{}", err.message);
    assert_eq!(definitions(&state), before);
    assert!(state.mstore.agent_def_list().unwrap().iter().all(|d| d.name != "Lead 4"));
}

/// The worker is in My Agents, on its account, before it is first started, and a list that is already open is told once it is.
#[tokio::test]
async fn a_worker_is_in_my_agents() {
    let state = test_state();
    let (def, _, block_id) = seed_leader(&state, "claude", "host", json!({})).await;
    let leader = leader_at(&state, block_id).map_err(|e| e.message).unwrap();
    let mut worker = crate::server::agent_handlers::copy_definition(&state.mstore, &state.id_store, &state.identity_store, &def.id, "Lead 6", false).unwrap();
    let account = account_of(&leader_account(&def));
    // What an open list finds each time it is told to look again.
    let found = std::sync::Arc::new(std::sync::Mutex::new(Vec::<bool>::new()));
    let (seen, store, id) = (found.clone(), state.mstore.clone(), worker.id.clone());
    state.broker.add_observer(std::sync::Arc::new(move |e: &crate::backend::mps::MuxEvent| {
        if e.event == "agents:changed" {
            let rows = store.instance_list_named(10, None, None, true).unwrap();
            seen.lock().unwrap().push(rows.iter().any(|i| i.definition_id == id));
        }
    }));
    set_up_worker(&state, &leader, &mut worker, &WorkerRuntime::default(), &account).unwrap();
    assert_eq!(found.lock().unwrap().last(), Some(&true), "an open list is told when the worker is in it");

    let listed = state.mstore.instance_list_named(10, None, Some(&account.id), true).unwrap();
    assert_eq!(listed.iter().map(|i| (i.definition_id.as_str(), i.instance_name.as_str(), i.status.as_str())).collect::<Vec<_>>(), [(worker.id.as_str(), "Lead 6", "stopped")]);
    assert_eq!(worker_of(&state.mstore, &worker.id).as_deref(), Some(def.id.as_str()));
}

/// An open that fails after it made the worker's pane (a step after
/// `CreateBlock`) leaves neither the pane nor the definition: the leader's
/// place is free again.
#[tokio::test]
async fn a_worker_whose_open_fails_after_its_pane_exists_leaves_no_pane_behind() {
    let state = test_state();
    let (def, tab, block_id) = seed_leader(&state, "claude", "host", json!({})).await;
    let fork = crate::server::agent_handlers::copy_definition(&state.mstore, &state.id_store, &state.identity_store, &def.id, "Lead 5", false).unwrap();
    // The pane `open_agent_inner` creates, mark included, before its later steps.
    let pane = new_block(
        &state,
        &tab,
        json!({ "view": "agent", "agentId": fork.id, COACHED_BY_META_KEY: { "agent": def.name, "id": def.id, "block_id": block_id } }),
    )
    .await;
    assert_eq!(live_workers_of(&state.mstore, &def.id), 1);

    discard_worker(&state, &tab, &fork.id).await;

    assert_eq!(live_workers_of(&state.mstore, &def.id), 0, "the leader's place is free");
    let tab_now: Tab = state.mstore.must_get(&tab).unwrap();
    assert!(!tab_now.blockids.contains(&pane), "the pane is gone");
    assert!(tab_now.blockids.contains(&block_id), "the leader's own pane stays");
    assert!(state.mstore.agent_def_list().unwrap().iter().all(|d| d.id != fork.id), "and so is the definition");
}

/// A worker reopened from My Agents gets a pane without `agent:coached_by`
/// (the ordinary open writes none); its definition still says whose worker it
/// is, so it can't spawn and still counts toward its leader (#5023).
#[tokio::test]
async fn a_worker_reopened_without_its_pane_mark_is_still_a_worker() {
    let state = test_state();
    let (lead, tab, _) = seed_leader(&state, "claude", "host", json!({})).await;
    let worker = crate::server::agent_handlers::copy_definition(&state.mstore, &state.id_store, &state.identity_store, &lead.id, "Lead Helper", false).unwrap();
    let mark = crate::backend::storage::store::AgentContent {
        agent_id: worker.id.clone(),
        content_type: WORKER_OF_CONTENT.to_string(),
        content: json!({ "agent": lead.name, "id": lead.id }).to_string(),
        updated_at: 1,
    };
    state.mstore.agent_content_set(&mark).unwrap();
    // Reopened: a pane of the worker's definition, no mark on it.
    let pane = new_block(&state, &tab, json!({ "view": "agent", "agentId": worker.id })).await;
    state.reactive_handler.register_agent(&worker.slug, &pane, Some(&tab)).unwrap();
    assert_eq!(live_workers_of(&state.mstore, &lead.id), 1, "still counts toward its leader");
    let (status, body) = spawn(&state, request(sign_auth(&state, &worker.slug), "implement the spec")).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
    assert!(body["error"].as_str().unwrap().starts_with("WORKER_CANNOT_SPAWN"), "{body}");
    // A fork of the worker (the pane's Fork) isn't its leader's worker.
    let fork = crate::server::agent_handlers::copy_definition(&state.mstore, &state.id_store, &state.identity_store, &worker.id, "", true).unwrap();
    assert_eq!(worker_of(&state.mstore, &fork.id), None);
    assert_eq!(worker_of(&state.mstore, &worker.id).as_deref(), Some(lead.id.as_str()));
    // A client can't clear or forge it.
    assert!(client_may_write_content(WORKER_OF_CONTENT).is_err());
    assert!(client_may_write_content("soul").is_ok());
}

/// A pane's failure counts against the account its run was on, not the one
/// its agent is linked to now (#5023).
#[tokio::test]
async fn a_failure_counts_against_the_account_the_run_was_on() {
    let state = test_state();
    let (def, tab, block) = seed_leader(&state, "claude", "host", json!({})).await;
    state.id_store.identity_upsert(&account("old", "old@example.com", "valid")).unwrap();
    // A pane of another agent, linked to the leader's account now, whose
    // failed run was on "old".
    let agent = uuid::Uuid::new_v4().to_string();
    let mut other = test_agent_def(&agent, &format!("Busy {}", &agent[..8]), "claude", "host", 1, "");
    state.mstore.agent_def_insert(&mut other).unwrap();
    state.identity_store.agent_identity_link(&agent, &leader_account(&def).id, "claude").unwrap();
    let failure = json!({ "code": "usage_limit", "title": "t", "detail": "d", "retryable": false });
    let pane = new_block(&state, &tab, json!({ "view": "agent", "agentId": agent, LAST_FAILURE_META_KEY: failure, RUN_ACCOUNT_META_KEY: "old" })).await;
    let a = choose_account(&state, &leader_in(&state, &def, &block), "claude", None).unwrap();
    assert_eq!((a.id.as_str(), a.note), (leader_account(&def).id.as_str(), None), "the leader's account didn't fail");
    let e = choose_account(&state, &leader_in(&state, &def, &block), "claude", Some("old")).unwrap_err();
    assert!(e.message.starts_with("ACCOUNT_CANT_RUN: old@example.com"), "{}", e.message);
    // The spawn notes the account a run resolves.
    note_run_account(&state.mstore, &state.identity_store, &pane);
    let meta = state.mstore.get::<Block>(&pane).unwrap().unwrap().meta;
    assert_eq!(meta.get(RUN_ACCOUNT_META_KEY), Some(&json!(leader_account(&def).id)));
}

/// A run that starts on another account than the last one leaves that account's usage limit or refused
/// sign-in behind: it can land after a move cleared it (the old process's turn ending), and a pane that
/// stays limited holds its messages, so nothing would run to clear it. Other failures, and a run on the same
/// account, keep theirs.
#[tokio::test]
async fn a_run_on_another_account_drops_the_last_accounts_limit() {
    let state = test_state();
    let (def, tab, _) = seed_leader(&state, "claude", "host", json!({})).await;
    state.id_store.identity_upsert(&account("old", "old@example.com", "valid")).unwrap();
    let agent = uuid::Uuid::new_v4().to_string();
    let mut other = test_agent_def(&agent, &format!("Moved {}", &agent[..8]), "claude", "host", 1, "");
    state.mstore.agent_def_insert(&mut other).unwrap();
    state.identity_store.agent_identity_link(&agent, &leader_account(&def).id, "claude").unwrap();
    let failure_of = |code: &str| json!({ "code": code, "title": "t", "detail": "d", "retryable": false });
    let own = leader_account(&def).id;
    let mut panes = Vec::new();
    for (code, run_on) in [("usage_limit", "old"), ("auth", "old"), ("rate_limited", "old"), ("usage_limit", own.as_str())] {
        let meta = json!({ "view": "agent", "agentId": agent, LAST_FAILURE_META_KEY: failure_of(code), RUN_ACCOUNT_META_KEY: run_on });
        panes.push((code, run_on == "old", new_block(&state, &tab, meta).await));
    }
    for (_, _, pane) in &panes {
        note_run_account(&state.mstore, &state.identity_store, pane);
    }
    for (code, was_on_old, pane) in &panes {
        let meta = state.mstore.get::<Block>(pane).unwrap().unwrap().meta;
        assert_eq!(meta.get(RUN_ACCOUNT_META_KEY), Some(&json!(own)));
        let dropped = *was_on_old && matches!(*code, "usage_limit" | "auth");
        assert_eq!(meta.get(LAST_FAILURE_META_KEY).is_none(), dropped, "{code} from a run on {}", if *was_on_old { "the old account" } else { "this account" });
    }
}

/// `Agents` `workers` (§3.4): a leader's open workers, marked on the pane or
/// only on the definition (a reopened worker), with their last report; never
/// another agent's panes.
#[tokio::test]
async fn a_leaders_workers_are_listed_with_their_last_report() {
    let state = test_state();
    let (lead, tab, lead_pane) = seed_leader(&state, "claude", "host", json!({})).await;
    let marked = crate::server::agent_handlers::copy_definition(&state.mstore, &state.id_store, &state.identity_store, &lead.id, "Lead Helper A", false).unwrap();
    let reopened = crate::server::agent_handlers::copy_definition(&state.mstore, &state.id_store, &state.identity_store, &lead.id, "Lead Helper B", false).unwrap();
    state
        .mstore
        .agent_content_set(&crate::backend::storage::store::AgentContent {
            agent_id: reopened.id.clone(),
            content_type: WORKER_OF_CONTENT.to_string(),
            content: json!({ "agent": lead.name, "id": lead.id }).to_string(),
            updated_at: 1,
        })
        .unwrap();
    let a = new_block(&state, &tab, json!({ "view": "agent", "agentId": marked.id, COACHED_BY_META_KEY: { "agent": lead.name, "id": lead.id, "block_id": lead_pane } })).await;
    let b = new_block(&state, &tab, json!({ "view": "agent", "agentId": reopened.id })).await;
    new_block(&state, &tab, json!({ "view": "agent", "agentId": "someone-else" })).await;
    let audit: Vec<crate::backend::reactive::AuditLogEntry> = vec![serde_json::from_value(json!({
        "timestamp": 1234, "source_agent": marked.slug, "target_agent": lead.slug, "block_id": lead_pane,
        "message_hash": "h", "message_length": 1, "success": true, "request_id": "r"
    }))
    .unwrap()];

    crate::backend::worker_notes::absorb(&audit);
    let listed = workers_of(&state.mstore, &lead.id);
    let mut got: Vec<(String, String, Option<u64>)> = listed.iter().map(|w| (w.name.clone(), w.block_id.clone(), w.last_report_ms)).collect();
    got.sort();
    assert_eq!(got, vec![("Lead Helper A".into(), a, Some(1234)), ("Lead Helper B".into(), b, None)]);
    assert_eq!(listed.iter().find(|w| w.name == "Lead Helper A").unwrap().message_to, marked.slug);
    assert!(workers_of(&state.mstore, &marked.id).is_empty(), "a worker has no workers");
    assert!(workers_of(&state.mstore, "").is_empty());
}

/// A parked worker still counts against the leader's cap, as it counts in the leader's list.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_parked_worker_counts_against_the_leaders_cap() {
    let state = test_state();
    let (lead, tab, lead_pane) = seed_leader(&state, "claude", "host", json!({})).await;
    let worker = crate::server::agent_handlers::copy_definition(&state.mstore, &state.id_store, &state.identity_store, &lead.id, "Lead Helper D", false).unwrap();
    let block = new_block(&state, &tab, json!({ "view": "agent", "agentId": worker.id, COACHED_BY_META_KEY: { "agent": lead.name, "id": lead.id, "block_id": lead_pane } })).await;
    assert_eq!(live_workers_of(&state.mstore, &lead.id), 1);
    crate::sagas::park_agents_tests::dispatch_apply(&state, agentmux_common::ipc::Command::ParkBlock { tab_id: tab.clone(), block_id: block }).await;
    assert_eq!(live_workers_of(&state.mstore, &lead.id), 1, "parked, it still runs");
}

/// An account is blocked by a parked agent's usage limit as by a pane's.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_parked_agents_usage_limit_blocks_its_account() {
    let state = test_state();
    let (_, tab, _) = seed_leader(&state, "claude", "host", json!({})).await;
    let accounts = [account("limited", "l@example.com", "valid")];
    state.id_store.identity_upsert(&accounts[0]).unwrap();
    let failure = json!({ "code": "usage_limit", "title": "t", "detail": "d", "retryable": false });
    let block = new_block(&state, &tab, json!({ "view": "agent", "agentId": "a-parked", LAST_FAILURE_META_KEY: failure, RUN_ACCOUNT_META_KEY: "limited" })).await;
    crate::sagas::park_agents_tests::dispatch_apply(&state, agentmux_common::ipc::Command::ParkBlock { tab_id: tab.clone(), block_id: block }).await;

    let blocked = account_blocks_at(&state, &accounts, agentmux_common::time::now_ms_u64());

    assert!(blocked.get("limited").is_some_and(|why| why.contains("out of quota")), "{blocked:?}");
}

/// A model route's own credits running out is the route key's balance, not the plan's quota: the account of the pane on it
/// stays free to take work.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_model_route_out_of_credits_does_not_block_the_plan_account() {
    let state = test_state();
    let (_, tab, _) = seed_leader(&state, "claude", "host", json!({})).await;
    let accounts = [account("routed", "r@example.com", "valid")];
    state.id_store.identity_upsert(&accounts[0]).unwrap();
    let failure = json!({ "code": "usage_limit", "title": crate::agents::failure::ROUTE_CREDITS_TITLE, "detail": "d", "retryable": false });
    new_block(&state, &tab, json!({ "view": "agent", "agentId": "a-routed", LAST_FAILURE_META_KEY: failure, RUN_ACCOUNT_META_KEY: "routed" })).await;

    let blocked = account_blocks_at(&state, &accounts, agentmux_common::time::now_ms_u64());

    assert!(!blocked.contains_key("routed"), "{blocked:?}");
}

/// `agent.list` lists a parked agent, with no tab.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn agent_list_includes_a_parked_agent_with_an_empty_tab() {
    let state = test_state();
    let (_, tab, _) = seed_leader(&state, "claude", "host", json!({})).await;
    let block = new_block(&state, &tab, json!({ "view": "agent", "agentId": "a-listed", "agentProvider": "claude" })).await;
    crate::sagas::park_agents_tests::dispatch_apply(&state, agentmux_common::ipc::Command::ParkBlock { tab_id: tab.clone(), block_id: block.clone() }).await;

    let listed = crate::server::app_api::agent_io::agent_list_entries(&state.mstore, crate::backend::turn_gate::GateMode::Off).unwrap();

    let entry = listed.iter().find(|e| e.block_id == block).expect("the parked agent is listed");
    assert_eq!((entry.agent_id.as_str(), entry.tab_id.as_str()), ("a-listed", ""));
}

/// `agent.list` says `muxapi_only` for an agent whose own tools the turn gate does not cover, while the gate is on.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn agent_list_says_which_agents_the_turn_gate_covers_only_by_muxapi() {
    use crate::backend::turn_gate::GateMode;
    let state = test_state();
    let (_, tab, _) = seed_leader(&state, "claude", "host", json!({})).await;
    let other = new_block(&state, &tab, json!({ "view": "agent", "agentId": "a-gate-codex", "agentProvider": "codex" })).await;
    let claude = new_block(&state, &tab, json!({ "view": "agent", "agentId": "a-gate-claude", "agentProvider": "claude" })).await;
    let gate_of = |mode, block: &str| crate::server::app_api::agent_io::agent_list_entries(&state.mstore, mode).unwrap().into_iter().find(|e| e.block_id == block).unwrap().gate;
    assert_eq!(gate_of(GateMode::Shadow, &other).as_deref(), Some("muxapi_only"));
    assert_eq!(gate_of(GateMode::Shadow, &claude), None);
    assert_eq!(gate_of(GateMode::Off, &other), None);
}

/// A worker whose pane was closed with `agents:always_available` on is parked, not gone: its leader still lists it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_parked_worker_is_still_listed_for_its_leader() {
    let state = test_state();
    let (lead, tab, lead_pane) = seed_leader(&state, "claude", "host", json!({})).await;
    let worker = crate::server::agent_handlers::copy_definition(&state.mstore, &state.id_store, &state.identity_store, &lead.id, "Lead Helper C", false).unwrap();
    let block = new_block(&state, &tab, json!({ "view": "agent", "agentId": worker.id, COACHED_BY_META_KEY: { "agent": lead.name, "id": lead.id, "block_id": lead_pane } })).await;
    crate::sagas::park_agents_tests::dispatch_apply(&state, agentmux_common::ipc::Command::ParkBlock { tab_id: tab.clone(), block_id: block.clone() }).await;

    let listed: Vec<String> = workers_of(&state.mstore, &lead.id).into_iter().map(|w| w.block_id).collect();

    assert_eq!(listed, vec![block]);
}

/// The mark is srv's: a client can neither write it on an existing pane nor
/// bring it into a new one.
#[test]
fn a_client_cannot_write_who_coaches_a_pane() {
    let mut meta = MetaMapType::new();
    meta.insert(COACHED_BY_META_KEY.to_string(), json!({ "agent": "Boss", "id": "x", "block_id": "y" }));
    let e = crate::server::browser_owner::guard_client_meta_write("block:b1", &meta).unwrap_err();
    assert!(e.contains(COACHED_BY_META_KEY), "{e}");
    let removed = crate::server::browser_owner::strip_srv_only_keys(&mut meta);
    assert_eq!(removed, vec![COACHED_BY_META_KEY]);
    assert!(meta.is_empty());
}

#[test]
fn the_notice_names_the_worker_its_model_and_who_pays() {
    let m = consent_message(Some("Loap-4"), Some("sonnet"), &WorkerRuntime { placement: container::Placement::AsSource, ..Default::default() }, &account_of(&account("a1", "me@example.com", "valid")));
    assert!(m.starts_with("Loap-4 on sonnet, from its leader's instructions"), "{m}");
    assert!(m.contains("It runs on the account me@example.com."), "{m}");
    assert!(m.ends_with("It spends tokens until it is stopped."), "{m}");
    assert_eq!(one_line(&"x".repeat(500), 400).chars().count(), 401);
    let boxed = container::Placement::Container(container::ContainerPlan { image: "ghcr.io/agentmuxai/agent-base:developer".into(), memory_mb: Some("8192".into()), cpus: None });
    let m = consent_message(Some("Loap-4"), Some("sonnet"), &WorkerRuntime { placement: boxed, ..Default::default() }, &account_of(&account("a1", "me@example.com", "valid")));
    assert!(m.contains("Loap-4 on sonnet in a container (ghcr.io/agentmuxai/agent-base:developer), memory 8192 MB, from its leader's instructions"), "the notice says it runs in a container: {m}");
}

/// A worker is a new agent, not a fork: the pane's Fork carries the
/// conversation, and Claude resumes a session only for a definition recorded
/// as a fork. So no lineage, a slug of its own name, and no account copied.
#[tokio::test]
async fn a_worker_is_a_new_agent_not_one_of_the_leaders_forks() {
    let state = test_state();
    let (def, _, _) = seed_leader(&state, "claude", "host", json!({})).await;
    let worker = crate::server::agent_handlers::copy_definition(&state.mstore, &state.id_store, &state.identity_store, &def.id, "Lead Helper", false).unwrap();
    assert_eq!((worker.parent_id.as_str(), worker.branch_label.as_str()), ("", ""));
    assert_eq!(worker.slug, "lead-helper");
    assert!(state.identity_store.agent_identity_list_for_agent(&worker.id).unwrap().is_empty(), "the spawn links the account it chose");
    assert_eq!(state.mstore.agent_content_get_all(&worker.id).unwrap().len(), state.mstore.agent_content_get_all(&def.id).unwrap().len());
    // The pane's Fork still makes a fork.
    let fork = crate::server::agent_handlers::copy_definition(&state.mstore, &state.id_store, &state.identity_store, &def.id, "", true).unwrap();
    assert_eq!(fork.parent_id, def.id);
    assert!(!state.identity_store.agent_identity_list_for_agent(&fork.id).unwrap().is_empty(), "a fork keeps its source's account");
    let e = crate::server::agent_handlers::copy_definition(&state.mstore, &state.id_store, &state.identity_store, &def.id, " ", false).unwrap_err();
    assert!(e.contains("needs a name"), "{e}");
}

fn leader_in(state: &AppState, def: &AgentDefinition, block_id: &str) -> Leader {
    let _ = state;
    Leader { block_id: block_id.to_string(), def: def.clone() }
}

/// A pane on `account_id`'s agent `agent_id` whose last run ended on `code`.
async fn failing_pane(state: &AppState, tab: &str, account_id: &str, code: &str) {
    let agent = uuid::Uuid::new_v4().to_string();
    let mut def = test_agent_def(&agent, &format!("Busy {}", &agent[..8]), "claude", "host", 1, "");
    state.mstore.agent_def_insert(&mut def).unwrap();
    state.identity_store.agent_identity_link(&agent, account_id, "claude").unwrap();
    let failure = json!({ "code": code, "title": "t", "detail": "d", "retryable": false });
    new_block(state, tab, json!({ "view": "agent", "agentId": agent, LAST_FAILURE_META_KEY: failure })).await;
}

#[tokio::test]
async fn a_worker_runs_on_the_leaders_account_while_it_can() {
    let state = test_state();
    let (def, _, block) = seed_leader(&state, "claude", "host", json!({})).await;
    state.id_store.identity_upsert(&account("other", "other@example.com", "valid")).unwrap();
    let a = choose_account(&state, &leader_in(&state, &def, &block), "claude", None).unwrap();
    assert_eq!((a.id, a.note), (leader_account(&def).id, None));
}

/// The leader's account is out of quota (a pane on it hit the plan's limit)
/// or signed out: the worker runs on another of the user's, and says why.
#[tokio::test]
async fn a_worker_moves_to_another_account_when_the_leaders_cannot_run() {
    let state = test_state();
    let (def, tab, block) = seed_leader(&state, "claude", "host", json!({})).await;
    let own = leader_account(&def);
    state.id_store.identity_upsert(&account("signed-out", "out@example.com", "needs_reauth")).unwrap();
    state.id_store.identity_upsert(&account("spare", "spare@example.com", "valid")).unwrap();
    failing_pane(&state, &tab, &own.id, "usage_limit").await;
    let a = choose_account(&state, &leader_in(&state, &def, &block), "claude", None).unwrap();
    assert_eq!(a.id, "spare", "skips the signed-out one too");
    let note = a.note.unwrap();
    assert!(note.contains("is out of quota") && note.ends_with("so it runs on spare@example.com instead."), "{note}");
    // A rate limit is transient, not the account's quota.
    let state = test_state();
    let (def, tab, block) = seed_leader(&state, "claude", "host", json!({})).await;
    failing_pane(&state, &tab, &leader_account(&def).id, "rate_limited").await;
    assert_eq!(choose_account(&state, &leader_in(&state, &def, &block), "claude", None).unwrap().note, None);
}

/// A container worker signs in on its own, so it is not put on another account when the leader's can't run: the
/// refusal says why, and a named account (or the leader's own, while it can run) is still allowed.
#[tokio::test]
async fn a_container_worker_is_not_put_on_another_account_when_the_leaders_cannot_run() {
    let state = test_state();
    let (def, tab, block) = seed_leader(&state, "claude", "host", json!({})).await;
    let own = leader_account(&def);
    state.id_store.identity_upsert(&account("spare", "spare@example.com", "valid")).unwrap();
    let leader = leader_in(&state, &def, &block);
    // While the leader's account can run, a container worker follows it as any worker does.
    assert_eq!(choose_account_for(&state, &leader, "claude", None, true).unwrap().id, own.id);
    failing_pane(&state, &tab, &own.id, "usage_limit").await;
    let e = choose_account_for(&state, &leader, "claude", None, true).unwrap_err();
    assert!(e.message.starts_with("NO_ACCOUNT") && e.message.contains("signs in on its own"), "{}", e.message);
    // A host worker still moves, and a named account is still the caller's choice.
    assert_eq!(choose_account_for(&state, &leader, "claude", None, false).unwrap().id, "spare");
    assert_eq!(choose_account_for(&state, &leader, "claude", Some("spare@example.com"), true).unwrap().id, "spare");
}

/// An out-of-quota block lifts at its reset, with the pane still open
/// (SPEC_UNRESPONSIVE_AGENTS_2026_10_23.md §6.3); a sign-in refusal has no
/// reset and stays.
#[tokio::test]
async fn an_out_of_quota_block_expires_at_its_reset() {
    let state = test_state();
    let (_, tab, _) = seed_leader(&state, "claude", "host", json!({})).await;
    let accounts = [account("weekly", "w@example.com", "valid"), account("nodate", "n@example.com", "valid"), account("auth", "a@example.com", "valid")];
    for a in &accounts {
        state.id_store.identity_upsert(a).unwrap();
    }
    let now = agentmux_common::time::now_ms_u64();
    let limited = json!({ "code": "usage_limit", "title": "t", "detail": "d", "retryable": false, "resetsAtMs": now + 60_000 });
    new_block(&state, &tab, json!({ "view": "agent", "agentId": "a1", LAST_FAILURE_META_KEY: limited, RUN_ACCOUNT_META_KEY: "weekly" })).await;
    let no_reset = json!({ "code": "usage_limit", "title": "t", "detail": "d", "retryable": false });
    new_block(&state, &tab, json!({ "view": "agent", "agentId": "a2", LAST_FAILURE_META_KEY: no_reset, RUN_ACCOUNT_META_KEY: "nodate" })).await;
    let auth = json!({ "code": "auth", "title": "t", "detail": "d", "retryable": false });
    new_block(&state, &tab, json!({ "view": "agent", "agentId": "a3", LAST_FAILURE_META_KEY: auth, RUN_ACCOUNT_META_KEY: "auth" })).await;
    let mut before: Vec<String> = account_blocks_at(&state, &accounts, now).into_keys().collect();
    before.sort();
    assert_eq!(before, ["auth", "nodate", "weekly"]);
    let mut after: Vec<String> = account_blocks_at(&state, &accounts, now + 60_000).into_keys().collect();
    after.sort();
    assert_eq!(after, ["auth", "nodate"], "the weekly limit reset");
}

/// The accounts come from this channel's store, the one a spawn launches
/// with (`resolve_account_for_spawn`); the global mirror can hold an account
/// signed in only in another channel (#5023).
#[tokio::test]
async fn only_this_channels_accounts_are_candidates() {
    let mut state = test_state();
    let (def, tab, block) = seed_leader(&state, "claude", "host", json!({})).await;
    failing_pane(&state, &tab, &leader_account(&def).id, "usage_limit").await;
    // This channel's store, apart from the global mirror (`identity_store`,
    // which keeps the links): the leader's account and one more are signed
    // in here; the mirror also lists one signed in only elsewhere.
    let channel = std::sync::Arc::new(crate::backend::storage::store::Store::open_in_memory().unwrap());
    channel.apply_identity_schema_for_tests().unwrap();
    channel.identity_upsert(&leader_account(&def)).unwrap();
    channel.identity_upsert(&account("here", "here@example.com", "valid")).unwrap();
    state.identity_store.identity_upsert(&account("elsewhere", "aaa-elsewhere@example.com", "valid")).unwrap();
    state.id_store = channel;
    let a = choose_account(&state, &leader_in(&state, &def, &block), "claude", None).unwrap();
    assert_eq!(a.id, "here", "not the account signed in only in another channel");
}

#[tokio::test]
async fn an_account_asked_for_is_used_or_refused_with_why() {
    let state = test_state();
    let (def, tab, block) = seed_leader(&state, "claude", "host", json!({})).await;
    let leader = leader_in(&state, &def, &block);
    state.id_store.identity_upsert(&account("spare", "Spare@Example.com", "valid")).unwrap();
    state.id_store.identity_upsert(&account("tired", "tired@example.com", "valid")).unwrap();
    failing_pane(&state, &tab, "tired", "usage_limit").await;
    assert_eq!(choose_account(&state, &leader, "claude", Some("spare@example.com")).unwrap().id, "spare", "by email, any case");
    assert_eq!(choose_account(&state, &leader, "claude", Some("spare")).unwrap().id, "spare", "by id");
    let e = choose_account(&state, &leader, "claude", Some("tired")).unwrap_err();
    assert!(e.message.starts_with("ACCOUNT_CANT_RUN: tired@example.com is out of quota"), "{}", e.message);
    let e = choose_account(&state, &leader, "claude", Some("nobody@example.com")).unwrap_err();
    assert!(e.message.starts_with("UNKNOWN_ACCOUNT"), "{}", e.message);
}

#[tokio::test]
async fn with_no_account_that_can_run_nothing_is_started() {
    let state = test_state();
    let (def, tab, block) = seed_leader(&state, "claude", "host", json!({})).await;
    failing_pane(&state, &tab, &leader_account(&def).id, "auth").await;
    let e = choose_account(&state, &leader_in(&state, &def, &block), "claude", None).unwrap_err();
    assert!(e.message.starts_with("NO_ACCOUNT: your account") && e.message.contains("had its sign-in refused"), "{}", e.message);
}

// ---- spawn_many (the countdown buttons spec §5) ----

fn spec(name: &str, brief: &str) -> SpawnWorkerSpec {
    SpawnWorkerSpec { name: Some(name.into()), model: None, effort: None, account: None, brief: brief.into(), container: Default::default(), route: Default::default(), pane: false }
}

async fn spawn_many_via_http(state: &AppState, auth: UiAutomationAuth, workers: Vec<SpawnWorkerSpec>) -> (StatusCode, serde_json::Value) {
    let req = agentmux_common::api_types::SpawnManyRequest { auth, workers, user_instruction: String::new() };
    let resp = handle_agent_spawn_many(State(state.clone()), None, Json(req)).await;
    let status = resp.status();
    let body = axum::body::to_bytes(resp.into_body(), usize::MAX).await.unwrap();
    (status, serde_json::from_slice(&body).unwrap_or_default())
}

/// Everything that can be checked is checked before anything is made: a bad worker anywhere in the list
/// refuses the call, says which, and creates nothing.
#[tokio::test]
async fn a_batch_with_one_bad_worker_is_refused_whole_and_names_it() {
    let state = test_state();
    let (def, _, _) = seed_leader(&state, "claude", "host", json!({})).await;
    let before = definitions(&state);
    let auth = || sign_auth(&state, &def.slug);

    let (status, body) = spawn_many_via_http(&state, auth(), vec![spec("Batch A", "do a"), spec("Batch B", "  ")]).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    assert!(body["error"].as_str().unwrap().contains("worker 2: a brief is required"), "{body}");

    let (status, body) = spawn_many_via_http(&state, auth(), vec![spec("Batch A", "do a"), spec("batch a", "do b")]).await;
    assert_eq!(status, StatusCode::CONFLICT, "{body}");
    assert!(body["error"].as_str().unwrap().contains("worker 2") && body["error"].as_str().unwrap().contains("named twice"), "{body}");

    let mut bad_model = spec("Batch C", "do c");
    bad_model.model = Some("gpt-5".into());
    let (status, body) = spawn_many_via_http(&state, auth(), vec![spec("Batch A", "do a"), bad_model]).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    assert!(body["error"].as_str().unwrap().contains("worker 2") && body["error"].as_str().unwrap().contains("unknown model"), "{body}");

    let (status, body) = spawn_many_via_http(&state, auth(), vec![]).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    assert_eq!(definitions(&state), before, "nothing was made");
}

/// The leader's limit counts the whole batch: two asked with one place left is refused, with the room said.
#[tokio::test]
async fn a_batch_over_the_leaders_limit_is_refused_whole() {
    let state = test_state();
    let (def, tab, _) = seed_leader(&state, "claude", "host", json!({})).await;
    for _ in 1..MAX_LIVE_WORKERS {
        new_block(&state, &tab, json!({ "view": "agent", COACHED_BY_META_KEY: { "agent": def.name, "id": def.id, "block_id": "x" } })).await;
    }
    let before = definitions(&state);
    let (status, body) = spawn_many_via_http(&state, sign_auth(&state, &def.slug), vec![spec("Batch A", "do a"), spec("Batch B", "do b")]).await;
    assert_eq!(status, StatusCode::CONFLICT, "{body}");
    let error = body["error"].as_str().unwrap();
    assert!(error.starts_with("TOO_MANY_WORKERS") && error.contains(&format!("you have {} workers open and asked for 2", MAX_LIVE_WORKERS - 1)) && error.contains("room for 1"), "{error}");
    assert_eq!(definitions(&state), before);
}

/// One card covers all of them and, stopped, nothing is created.
#[tokio::test]
async fn when_the_person_stops_it_a_batch_creates_nothing() {
    let state = test_state();
    let (def, _, block_id) = seed_leader(&state, "claude", "host", json!({})).await;
    person_stops_it(&state, &block_id).await;
    let before = definitions(&state);
    let (status, body) = spawn_many_via_http(&state, sign_auth(&state, &def.slug), vec![spec("Batch A", "do a"), spec("Batch B", "do b")]).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
    assert!(body["error"].as_str().unwrap().starts_with("NOT_ALLOWED"), "{body}");
    assert_eq!(definitions(&state), before);
}

/// One question lists every worker.
#[test]
fn the_one_prompt_lists_every_worker() {
    let account = WorkerAccount { id: "a1".into(), label: "me@example.com".into(), provider: "claude".into(), note: None };
    let planned = vec![
        many::Planned { name: Some("Batch A".into()), brief: "first task\nmore".into(), runtime: WorkerRuntime::default(), account: account.clone() },
        many::Planned { name: None, brief: "second task".into(), runtime: worker_runtime("claude", "", Some("sonnet"), None).unwrap(), account },
    ];
    let m = many::consent_message_many(&planned);
    assert!(m.starts_with("• Batch A, account me@example.com: first task more"), "{m}");
    assert!(m.contains("• a new agent on sonnet, account me@example.com: second task"), "{m}");
    assert!(m.ends_with("They spend tokens until they are stopped."), "{m}");
}

/// A name made for an unnamed worker skips the ones the same batch gave to later workers.
#[tokio::test]
async fn a_generated_worker_name_skips_the_names_a_batch_asked_for() {
    let state = test_state();
    let asked: std::collections::HashSet<String> = ["lead worker 1".to_string()].into();
    assert_eq!(next_worker_name(&state.mstore, "Lead", &asked), "Lead worker 2");
    assert_eq!(next_worker_name(&state.mstore, "Lead", &Default::default()), "Lead worker 1");
}

/// A leader's workers open in "<Leader> team" in the leader's workspace: made the first time, reused
/// after, one per leader, and the user's own tab is left alone.
#[tokio::test]
async fn a_leaders_workers_open_in_its_own_team_tab_made_once() {
    let state = test_state();
    let (def, tab, block_id) = seed_leader(&state, "claude", "host", json!({})).await;
    let leader = leader_in(&state, &def, &block_id);

    let team = team::team_tab(&state, &leader, &tab).await;
    assert_ne!(team, tab, "not the tab the leader is in");
    let made: Tab = state.mstore.must_get(&team).unwrap();
    assert_eq!(made.name, format!("{} team", def.name));
    let workspace = state.mstore.get_all::<crate::backend::obj::Workspace>().unwrap().into_iter().find(|w| w.tabids.contains(&tab)).unwrap();
    assert!(workspace.tabids.contains(&team), "in the leader's workspace");
    assert_eq!(team::team_tab(&state, &leader, &tab).await, team, "the next worker uses it");
    assert_eq!(workspace.tabids.len(), 2, "one team tab, however many workers");

    let other = test_agent_def("other-id", "Other", "claude", "host", 1, "");
    let other_leader = Leader { block_id: block_id.clone(), def: other };
    assert_ne!(team::team_tab(&state, &other_leader, &tab).await, team, "each leader has its own");
}

/// With no workspace to make a tab in, the worker opens where the leader is, as before.
#[tokio::test]
async fn without_a_workspace_to_make_a_team_tab_in_the_worker_opens_beside_the_leader() {
    let state = test_state();
    let (def, _tab, block_id) = seed_leader(&state, "claude", "host", json!({})).await;
    let leader = leader_in(&state, &def, &block_id);
    assert_eq!(team::team_tab(&state, &leader, "no-such-tab").await, "no-such-tab");
}

// Where a new agent runs, and `Agents create`.

fn container_ask(runtime: &str) -> ContainerAsk {
    ContainerAsk { runtime: Some(runtime.into()), ..Default::default() }
}

/// A seeded template: what `Agents create` makes an agent from.
fn seed_template(state: &AppState, name: &str, agent_type: &str) -> AgentDefinition {
    let slug = name.to_lowercase().replace(' ', "-");
    let mut def = test_agent_def(&format!("tpl-{slug}"), name, "claude", agent_type, 1, "");
    def.is_seeded = 1;
    state.mstore.agent_def_insert(&mut def).unwrap();
    def
}

async fn create(state: &AppState, req: CreateAgentRequest) -> (StatusCode, serde_json::Value) {
    let resp = handle_agent_create(State(state.clone()), None, Json(req)).await;
    let status = resp.status();
    let body = axum::body::to_bytes(resp.into_body(), usize::MAX).await.unwrap();
    (status, serde_json::from_slice(&body).unwrap_or_default())
}

fn create_request(auth: UiAutomationAuth, name: &str, template: &str) -> CreateAgentRequest {
    CreateAgentRequest { auth, name: name.into(), template: template.into(), account: None, container: Default::default(), model: None, route: Default::default(), user_instruction: String::new() }
}

/// With no Docker, a worker in a container is refused with the reason before the user is asked or anything is made.
#[tokio::test]
async fn a_container_worker_without_docker_is_refused_and_nothing_is_made() {
    let state = test_state();
    let (def, _, _) = seed_leader(&state, "claude", "host", json!({})).await;
    let before = definitions(&state);
    let mut req = request(sign_auth(&state, &def.slug), "implement the spec");
    req.container = container_ask("container");
    let (status, body) = spawn(&state, req).await;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE, "{body}");
    assert!(body["error"].as_str().unwrap().starts_with("DOCKER_UNAVAILABLE"), "{body}");
    assert_eq!(definitions(&state), before);
}

#[tokio::test]
async fn a_container_leader_cannot_start_a_native_worker_or_set_its_limits() {
    let state = test_state();
    let (def, _, _) = seed_leader(&state, "claude", "container", json!({})).await;
    let before = definitions(&state);
    let mut req = request(sign_auth(&state, &def.slug), "implement the spec");
    req.container = container_ask("native");
    let (status, body) = spawn(&state, req).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
    assert!(body["error"].as_str().unwrap().starts_with("CONTAINER_AGENT"), "{body}");
    let mut req = request(sign_auth(&state, &def.slug), "implement the spec");
    req.container = ContainerAsk { memory_mb: Some(json!(65536)), ..Default::default() };
    let (status, body) = spawn(&state, req).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
    assert!(body["error"].as_str().unwrap().contains("cannot set a container's limits"), "{body}");
    assert_eq!(definitions(&state), before);
}

#[tokio::test]
async fn a_batch_names_the_worker_whose_runtime_is_refused() {
    let state = test_state();
    let (def, _, block_id) = seed_leader(&state, "claude", "host", json!({})).await;
    let leader = leader_in(&state, &def, &block_id);
    let mut second = spec("Lead 6", "two");
    second.container = container_ask("container");
    let e = many::spawn_many(&state, leader, &[spec("Lead 5", "one"), second], "").await.unwrap_err();
    assert_eq!(e.status, StatusCode::SERVICE_UNAVAILABLE);
    assert!(e.message.starts_with("worker 2: DOCKER_UNAVAILABLE"), "{}", e.message);
}

#[tokio::test]
async fn create_refuses_a_forged_caller_a_worker_an_unknown_template_and_a_blank_name() {
    let state = test_state();
    let (def, _, _) = seed_leader(&state, "claude", "host", json!({})).await;
    seed_template(&state, "Claude Code", "host");
    let coached = json!({ COACHED_BY_META_KEY: { "agent": "Boss", "id": "boss-def", "block_id": "boss-pane" } });
    let (worker, _, _) = seed_leader(&state, "claude", "host", coached).await;
    let before = definitions(&state);

    let mut auth = sign_auth(&state, &def.slug);
    auth.sig = "forged".into();
    let (status, body) = create(&state, create_request(auth, "Fresh", "claude-code")).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED, "{body}");

    let (status, body) = create(&state, create_request(sign_auth(&state, &def.slug), "Fresh", "no-such-template")).await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{body}");
    assert!(body["error"].as_str().unwrap().starts_with("UNKNOWN_TEMPLATE"), "{body}");
    assert!(body["error"].as_str().unwrap().contains("the templates are: tpl-claude-code"), "{body}");

    let (status, body) = create(&state, create_request(sign_auth(&state, &def.slug), "  ", "claude-code")).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");

    let (status, body) = create(&state, create_request(sign_auth(&state, &worker.slug), "Fresh", "claude-code")).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
    assert!(body["error"].as_str().unwrap().starts_with("WORKER_CANNOT_SPAWN"), "{body}");
    assert_eq!(definitions(&state), before);
}

/// When the person stops it nothing is made; with Docker missing, a container is refused first.
#[tokio::test]
async fn create_shows_the_person_a_card_and_refuses_a_container_without_docker() {
    let state = test_state();
    let (def, _, block_id) = seed_leader(&state, "claude", "host", json!({})).await;
    person_stops_it(&state, &block_id).await;
    seed_template(&state, "Claude Code", "host");
    let before = definitions(&state);
    let (status, body) = create(&state, create_request(sign_auth(&state, &def.slug), "Fresh", "Claude Code")).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
    assert!(body["error"].as_str().unwrap().starts_with("NOT_ALLOWED"), "{body}");

    let mut req = create_request(sign_auth(&state, &def.slug), "Fresh", "Claude Code");
    req.container = container_ask("container");
    let (status, body) = create(&state, req).await;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE, "{body}");
    assert!(body["error"].as_str().unwrap().starts_with("DOCKER_UNAVAILABLE"), "{body}");
    assert_eq!(definitions(&state), before);
}

#[tokio::test]
async fn a_container_agent_cannot_create_a_host_agent() {
    let state = test_state();
    let (def, _, _) = seed_leader(&state, "claude", "container", json!({})).await;
    seed_template(&state, "Claude Code", "host");
    let before = definitions(&state);
    let (status, body) = create(&state, create_request(sign_auth(&state, &def.slug), "Fresh", "Claude Code")).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
    assert!(body["error"].as_str().unwrap().starts_with("CONTAINER_AGENT"), "{body}");
    assert_eq!(definitions(&state), before);
}

/// After the go-ahead: a host template made into a container agent with the developer image and limits, as a named,
/// user-owned agent that is not a worker and is not started.
#[tokio::test]
async fn a_created_agent_is_a_named_container_agent_with_its_limits_and_is_not_a_worker() {
    use crate::backend::container::image::DEFAULT_DEVELOPER_IMAGE;
    let state = test_state();
    let (lead, _, block_id) = seed_leader(&state, "claude", "host", json!({})).await;
    let leader = leader_in(&state, &lead, &block_id);
    let template = seed_template(&state, "Claude Code", "host");
    let placement = container::Placement::Container(container::ContainerPlan {
        image: DEFAULT_DEVELOPER_IMAGE.into(),
        memory_mb: Some("8192".into()),
        cpus: Some("4".into()),
    });
    let own = account_of(&leader_account(&lead));
    let body = create::make(&state, &leader, &template, "Naki Box", &placement, Some(&own), AccountLink::Auto, true).await.unwrap();
    assert_eq!(body["runtime"], "container");
    assert_eq!(body["container_image"], DEFAULT_DEVELOPER_IMAGE);
    assert_eq!(body["limits"], json!({ "memory_mb": "8192", "cpus": "4" }));
    assert_eq!(body["template"], "tpl-claude-code");

    let id = body["agent_id"].as_str().unwrap();
    let made = state.mstore.agent_def_get(id).unwrap().unwrap();
    assert_eq!((made.name.as_str(), made.is_seeded, made.agent_type.as_str(), made.environment.as_str()), ("Naki Box", 0, "container", "docker"));
    assert_eq!(made.container_image, DEFAULT_DEVELOPER_IMAGE);
    assert_eq!(state.mstore.container_limits_get(id).unwrap(), Some(("8192".to_string(), "4".to_string())));
    assert!(worker_of(&state.mstore, id).is_none(), "not a worker: no leader, no place among the caller's workers");
    assert_eq!(live_workers_of(&state.mstore, &lead.id), 0);

    // A second one with the same name is refused and leaves nothing.
    let before = definitions(&state);
    let e = create::make(&state, &leader, &template, "Naki Box", &placement, Some(&own), AccountLink::Auto, true).await.unwrap_err();
    assert_eq!(e.status, StatusCode::CONFLICT, "{}", e.message);
    assert_eq!(definitions(&state), before);
}

#[tokio::test]
async fn a_created_agent_can_be_a_native_one_from_a_container_template() {
    let state = test_state();
    let (lead, _, block_id) = seed_leader(&state, "claude", "host", json!({})).await;
    let leader = leader_in(&state, &lead, &block_id);
    let template = seed_template(&state, "Boxed", "container");
    let body = create::make(&state, &leader, &template, "On The Host", &container::Placement::Native, None, AccountLink::Auto, true).await.unwrap();
    assert_eq!(body["runtime"], "native");
    assert!(body["container_image"].is_null() && body["limits"].is_null());
    let made = state.mstore.agent_def_get(body["agent_id"].as_str().unwrap()).unwrap().unwrap();
    assert_eq!((made.agent_type.as_str(), made.environment.as_str()), ("host", "local"));
}

/// `account: none` makes an agent with no account link, however many accounts the user has.
#[tokio::test]
async fn an_agent_created_with_no_account_starts_signed_out() {
    let state = test_state();
    let (lead, _, block_id) = seed_leader(&state, "claude", "host", json!({})).await;
    let leader = leader_in(&state, &lead, &block_id);
    let template = seed_template(&state, "Claude Code", "host");
    let body = create::make(&state, &leader, &template, "Signed Out", &container::Placement::Native, None, AccountLink::SignedOut, true).await.unwrap();
    assert_eq!((body["signed_out"].as_bool(), body["account"].is_null()), (Some(true), true), "{body}");
    assert!(body["note"].as_str().unwrap().contains("signed out"), "{body}");
    let id = body["agent_id"].as_str().unwrap();
    assert!(state.identity_store.agent_identity_list_for_agent(id).unwrap().is_empty(), "no account is linked");
    let made = state.mstore.agent_def_get(id).unwrap().unwrap();
    assert!(crate::identity::resolver::effective_identity_links(&state.mstore, &state.identity_store, &made).unwrap().is_empty(), "nor through the template");
}

/// `none` is not an account's name: it is not looked up, and a template that carries an account is refused because the
/// agent would run on it.
#[tokio::test]
async fn create_with_no_account_is_not_an_account_lookup_and_refuses_a_template_with_one() {
    let state = test_state();
    let (def, _, block_id) = seed_leader(&state, "claude", "host", json!({})).await;
    person_stops_it(&state, &block_id).await;
    let template = seed_template(&state, "Claude Code", "host");
    let mut req = create_request(sign_auth(&state, &def.slug), "Out", &template.slug);
    req.account = Some(" None ".into());
    let (status, body) = create(&state, req).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
    assert!(body["error"].as_str().unwrap().starts_with("NOT_ALLOWED"), "it got as far as asking the person: {body}");

    state.identity_store.identity_upsert(&account("acct-template", "template@example.com", "valid")).unwrap();
    state.identity_store.agent_identity_link(&template.id, "acct-template", "claude").unwrap();
    let before = definitions(&state);
    let mut req = create_request(sign_auth(&state, &def.slug), "Out", &template.slug);
    req.account = Some("none".into());
    let (status, body) = create(&state, req).await;
    assert_eq!(status, StatusCode::CONFLICT, "{body}");
    assert!(body["error"].as_str().unwrap().starts_with("TEMPLATE_HAS_ACCOUNT"), "{body}");
    assert_eq!(definitions(&state), before);
}

// ---- model routes (docs/specs/SPEC_AGENT_MODEL_ROUTES_ANY_MODEL_SPAWN_AND_SWITCH_2026_11_06.md) ----

/// The Vault holds the OpenRouter key, as the person put it there.
fn with_route_key(state: &AppState) {
    crate::backend::vault::seal::use_test_key();
    let entry: crate::backend::vault::NewEntry = serde_json::from_value(json!({ "kind": "api-key", "label": "OpenRouter API key", "parts": { "value": "sk-or-test" } })).unwrap();
    crate::backend::vault::create(&state.identity_store, entry).unwrap();
}

fn on_route(model: Option<&str>) -> agentmux_common::api_types::RouteAsk {
    let _ = model;
    agentmux_common::api_types::RouteAsk { harness: None, route: Some("openrouter".into()) }
}

#[tokio::test]
async fn a_worker_on_a_route_needs_the_key_in_the_vault_and_the_person_is_shown_a_card_before_anything_is_made() {
    let state = test_state();
    let (def, _, block_id) = seed_leader(&state, "claude", "host", json!({})).await;
    person_stops_it(&state, &block_id).await;
    let before = definitions(&state);
    let mut req = request(sign_auth(&state, &def.slug), "implement the spec");
    req.model = None;
    req.route = on_route(None);
    let (status, body) = spawn(&state, req).await;
    assert_eq!(status, StatusCode::CONFLICT, "{body}");
    assert!(body["error"].as_str().unwrap().starts_with("KEY_MISSING") && body["error"].as_str().unwrap().contains("OpenRouter API key"), "{body}");

    with_route_key(&state);
    let mut req = request(sign_auth(&state, &def.slug), "implement the spec");
    req.model = None;
    req.route = on_route(None);
    let (status, body) = spawn(&state, req).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
    assert!(body["error"].as_str().unwrap().starts_with("NOT_ALLOWED"), "the person is shown the card: {body}");
    assert_eq!(definitions(&state), before);
}

#[tokio::test]
async fn a_route_that_is_unknown_or_for_another_harness_is_refused_before_the_user_is_asked() {
    let state = test_state();
    with_route_key(&state);
    let (def, _, _) = seed_leader(&state, "claude", "host", json!({})).await;
    let mut req = request(sign_auth(&state, &def.slug), "implement the spec");
    req.route.route = Some("nowhere".into());
    let (status, body) = spawn(&state, req).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    assert!(body["error"].as_str().unwrap().contains("openrouter"), "{body}");
    let mut req = request(sign_auth(&state, &def.slug), "implement the spec");
    req.route = agentmux_common::api_types::RouteAsk { harness: Some("no-such-cli".into()), route: None };
    let (status, body) = spawn(&state, req).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    assert!(body["error"].as_str().unwrap().contains("unknown harness"), "{body}");
}

#[tokio::test]
async fn a_worker_on_a_route_has_no_account_takes_the_routes_model_and_the_approval_says_who_pays() {
    let state = test_state();
    with_route_key(&state);
    let (def, _, block_id) = seed_leader(&state, "claude", "host", json!({})).await;
    let leader = leader_in(&state, &def, &block_id);
    let (provider, runtime) = route::choose(&state, &leader, &on_route(None), Some("deepseek/deepseek-v4-pro-0813"), None).unwrap();
    assert_eq!(provider, "claude");
    let choice = runtime.route.clone().unwrap();
    assert_eq!((choice.route.as_str(), choice.model.as_str()), ("openrouter", "deepseek/deepseek-v4-pro-0813"));
    assert!(runtime.model.is_none(), "the model is the route's, not a Claude one");
    let account = route::account(&state, &leader, &provider, &runtime, None).unwrap();
    assert!(account.id.is_empty(), "nothing to link");
    let m = consent_message(Some("Helper"), None, &runtime, &account);
    assert!(m.contains("DeepSeek V4 Pro") && m.contains("not to a plan") && !m.contains("account"), "{m}");
    let e = route::account(&state, &leader, &provider, &runtime, Some("me@example.com")).unwrap_err();
    assert!(e.message.contains("no account"), "{}", e.message);
}

#[tokio::test]
async fn a_worker_on_a_route_keeps_its_leaders_effort_but_not_its_leaders_claude_model() {
    // A leader on `claude-fable-5-1`: a worker started with that model sends per-turn effort the route's model answers with a 400.
    let state = test_state();
    with_route_key(&state);
    let (def, _, block_id) = seed_leader(&state, "claude", "host", json!({})).await;
    state.mstore.agent_last_runtime_set(&def.id, r#"{"permissionMode":"bypass","model":"claude-fable-5-1","effort":"high"}"#).unwrap();
    let leader = leader_in(&state, &def, &block_id);
    let (_, runtime) = route::choose(&state, &leader, &on_route(None), None, None).unwrap();
    assert!(runtime.route.is_some() && runtime.model.is_none());
    assert_eq!(runtime.effort.as_deref(), Some("high"), "the leader's effort");
    let stored: serde_json::Value = serde_json::from_str(&runtime.stored).unwrap();
    assert_eq!(stored, json!({ "permissionMode": "bypass", "effort": "high" }), "no model to start the harness with");
    // Off the route it is still the leader's model.
    let own = agentmux_common::api_types::RouteAsk { harness: None, route: Some("anthropic".into()) };
    let (_, plain) = route::choose(&state, &leader, &own, None, None).unwrap();
    assert_eq!(plain.model.as_deref(), Some("claude-fable-5-1"));
}

#[tokio::test]
async fn a_worker_inherits_its_leaders_route_unless_it_names_another_or_leaves_it() {
    let state = test_state();
    with_route_key(&state);
    let (def, _, block_id) = seed_leader(&state, "claude", "host", json!({})).await;
    crate::backend::model_gateway::launch::set_choice(&state.mstore, &def.id, "claude", "openrouter", "").unwrap();
    let leader = leader_in(&state, &def, &block_id);
    let none = agentmux_common::api_types::RouteAsk::default();
    let (_, inherited) = route::choose(&state, &leader, &none, None, None).unwrap();
    assert!(!inherited.route_asked, "the leader's own route, as it is, is not a new spend to ask about");
    assert_eq!(inherited.route.unwrap().model, "deepseek/deepseek-v4.1-flash-1017");
    let (_, named) = route::choose(&state, &leader, &on_route(None), None, None).unwrap();
    assert!(named.route_asked, "a route named in the request is always put to the person, even on their own turn");
    let (_, other_model) = route::choose(&state, &leader, &none, Some("deepseek/deepseek-v4-pro-0813"), None).unwrap();
    assert!(other_model.route_asked, "so is a different model than the leader's");
    let own = agentmux_common::api_types::RouteAsk { harness: None, route: Some("anthropic".into()) };
    let (_, plain) = route::choose(&state, &leader, &own, Some("sonnet"), None).unwrap();
    assert!(plain.route.is_none() && plain.model.as_deref() == Some("sonnet"), "the sign-in route is the harness's own");
}

#[tokio::test]
async fn a_worker_is_given_its_harness_and_route_by_srv_and_a_client_cannot_write_the_route() {
    let state = test_state();
    with_route_key(&state);
    let (def, _, block_id) = seed_leader(&state, "claude", "host", json!({})).await;
    let leader = leader_in(&state, &def, &block_id);
    let (_, runtime) = route::choose(&state, &leader, &on_route(None), None, None).unwrap();
    let mut worker = crate::server::agent_handlers::copy_definition(&state.mstore, &state.id_store, &state.identity_store, &def.id, "Route Helper", false).unwrap();
    route::apply(&state, &mut worker, &runtime).unwrap();
    let saved = crate::backend::model_gateway::launch::choice_of(&state.mstore, &worker.id).unwrap();
    assert_eq!((saved.route.as_str(), saved.model.as_str()), ("openrouter", "deepseek/deepseek-v4.1-flash-1017"));
    assert!(crate::backend::model_gateway::launch::choice_of(&state.mstore, &def.id).is_none(), "the leader's own choice is not touched");

    let other = agentmux_common::api_types::RouteAsk { harness: Some("codex".into()), route: None };
    let (provider, runtime) = route::choose(&state, &leader, &other, None, None).unwrap();
    assert_eq!(provider, "codex");
    let mut codex = crate::server::agent_handlers::copy_definition(&state.mstore, &state.id_store, &state.identity_store, &def.id, "Codex Helper", false).unwrap();
    route::apply(&state, &mut codex, &runtime).unwrap();
    assert_eq!(state.mstore.agent_def_get(&codex.id).unwrap().unwrap().provider, "codex");

    let e = client_may_write_content(crate::backend::model_gateway::launch::CONTENT_TYPE).unwrap_err();
    assert!(e.contains("written only by AgentMux"), "{e}");
}

#[tokio::test]
async fn a_created_agent_on_a_route_is_checked_against_its_templates_harness() {
    let state = test_state();
    with_route_key(&state);
    let (def, _, block_id) = seed_leader(&state, "claude", "host", json!({})).await;
    person_stops_it(&state, &block_id).await;
    let template = seed_template(&state, "Route Template", "host");
    let mut req = create_request(sign_auth(&state, &def.slug), "Route Box", &template.slug);
    req.route = agentmux_common::api_types::RouteAsk { harness: Some("codex".into()), route: Some("openrouter".into()) };
    let (status, body) = create(&state, req).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    assert!(body["error"].as_str().unwrap().contains("name a template for codex"), "{body}");
    let mut req = create_request(sign_auth(&state, &def.slug), "Route Box", &template.slug);
    req.route.route = Some("openrouter".into());
    req.model = Some("gpt-5".into());
    let (status, body) = create(&state, req).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    assert!(body["error"].as_str().unwrap().contains("does not serve"), "{body}");
    let mut req = create_request(sign_auth(&state, &def.slug), "Route Box", &template.slug);
    req.route.route = Some("openrouter".into());
    let (status, body) = create(&state, req).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
    assert!(body["error"].as_str().unwrap().starts_with("NOT_ALLOWED"), "the person is shown the card before anything is made: {body}");
    let mut req = create_request(sign_auth(&state, &def.slug), "Route Box", &template.slug);
    req.model = Some("sonnet".into());
    let (status, body) = create(&state, req).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    assert!(body["error"].as_str().unwrap().contains("needs a route"), "a model with no route is not silently dropped: {body}");
    let mut req = create_request(sign_auth(&state, &def.slug), "Route Box", &template.slug);
    req.model = Some("sonnet".into());
    req.route.route = Some("anthropic".into());
    let (status, body) = create(&state, req).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    assert!(body["error"].as_str().unwrap().contains("needs a route"), "nor under the harness's own sign-in: {body}");
}

#[path = "agent_import_tests.rs"]
mod agent_import_tests;

/// A worker that is taken back after its open went as far as a model-gateway token ends with no token: the rollback is the whole
/// delete, not a shorter one.
#[tokio::test]
async fn a_worker_taken_back_after_its_open_holds_no_gateway_token() {
    use crate::backend::model_gateway::{catalog::KEY_ROUTE_ID, token};
    let state = test_state();
    let (def, tab, _) = seed_leader(&state, "claude", "host", json!({})).await;
    let fork = crate::server::agent_handlers::copy_definition(&state.mstore, &state.id_store, &state.identity_store, &def.id, "Lead 6", false).unwrap();
    let minted = token::token_for(&fork.name, &fork.id, KEY_ROUTE_ID);
    assert!(token::grant_for(&minted).is_some(), "the token is live before the rollback");
    discard_worker(&state, &tab, &fork.id).await;
    assert!(token::grant_for(&minted).is_none(), "the token ended with the worker");
    assert!(state.mstore.agent_def_list().unwrap().iter().all(|d| d.id != fork.id));
}

/// The same for an agent whose set-up failed right after it was made.
#[tokio::test]
async fn an_agent_whose_set_up_failed_holds_no_gateway_token() {
    use crate::backend::model_gateway::{catalog::KEY_ROUTE_ID, token};
    let state = test_state();
    let (def, _, _) = seed_leader(&state, "claude", "host", json!({})).await;
    let made = crate::server::agent_handlers::copy_definition(&state.mstore, &state.id_store, &state.identity_store, &def.id, "Lead 7", false).unwrap();
    let minted = token::token_for(&made.name, &made.id, KEY_ROUTE_ID);
    assert!(token::grant_for(&minted).is_some());
    create::discard_created(&state, &made.id).await;
    assert!(token::grant_for(&minted).is_none(), "the token ended with the agent");
    assert!(state.mstore.agent_def_list().unwrap().iter().all(|d| d.id != made.id));
}

/// An agent that starts another gets it running with no pane unless it asks for one: the open is a start (the block is parked,
/// nothing is placed beside the leader), and the block is still marked as the leader's worker.
#[test]
fn a_worker_has_no_pane_unless_its_leader_asks_for_one() {
    let leader = Leader { block_id: "boss-pane".into(), def: test_agent_def("boss-def", "Boss", "claude", "host", 1, "") };
    let worker = test_agent_def("worker-def", "Boss worker 1", "claude", "host", 1, "");

    let (cmd, meta) = worker_open_plan(&leader, &worker, "tab-1", false, true);
    assert!(meta.contains_key(super::agent_attach::START_PARKED), "no pane: the open is a start, parked");
    assert_eq!((cmd.split_direction, cmd.split_reference_block_id, cmd.focus), (None, None, Some(false)), "nothing is placed in the layout");
    assert_eq!(meta[COACHED_BY_META_KEY]["block_id"], "boss-pane", "it is still the leader's worker");

    let (cmd, meta) = worker_open_plan(&leader, &worker, "tab-1", true, true);
    assert!(!meta.contains_key(super::agent_attach::START_PARKED), "a pane: placed in the layout, not parked");
    assert_eq!((cmd.split_direction.as_deref(), cmd.split_reference_block_id.as_deref()), (Some("right"), Some("boss-pane")), "right of the leader's pane");
    assert_eq!(meta[COACHED_BY_META_KEY]["id"], "boss-def");

    // A team tab the leader is not in has its own layout: a pane there is not split off the leader's.
    let (cmd, _) = worker_open_plan(&leader, &worker, "team-tab", true, false);
    assert_eq!((cmd.split_direction, cmd.split_reference_block_id), (None, None));
}

/// The request and the batch's worker ask for a pane with `pane`, and leave it out by default.
#[test]
fn a_spawn_request_asks_for_a_pane_only_when_it_says_so() {
    let r = request(UiAutomationAuth { agent_id: "boss".into(), ts_secs: 0, sig: String::new() }, "do it");
    assert!(!r.pane);
    assert!(!serde_json::to_value(&r).unwrap().as_object().unwrap().contains_key("pane"), "a default request carries no pane key");
    let mut asked = r.clone();
    asked.pane = true;
    assert_eq!(serde_json::to_value(&asked).unwrap()["pane"], true);
    let back: SpawnAgentRequest = serde_json::from_value(serde_json::to_value(&asked).unwrap()).unwrap();
    assert!(back.pane);
    assert!(!spec("w", "b").pane);
}
