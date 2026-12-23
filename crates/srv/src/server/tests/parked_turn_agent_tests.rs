// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! A per-turn agent with a controller and no turn, as every parked one is after a restart, must take messages: it was held as
//! not running until something ran a turn, and nothing did.

use agentmux_common::ipc::Command;

use crate::backend::blockcontroller;
use crate::backend::obj::{Block, MetaMapType};
use crate::backend::spawn_env::block_identity::persisted_agent_identity;
use crate::backend::storage::agents::{test_agent_instance, AgentDefinition, AgentInstance};
use crate::sagas::park_agents_tests::{dispatch_apply, seed_agent_block, seed_block, seed_workspace};
use crate::server::agent_handlers::turn_steps::register_turn_agent;
use crate::server::app_api::agent_attach::{set_desired, DESIRED_RUNNING, DESIRED_STOPPED};
use crate::server::tests::test_state;
use crate::server::AppState;

/// A parked per-turn agent under an id of its own (the reactive handler is the whole process's): its id and block.
async fn parked(state: &AppState) -> (String, String) {
    let (_ws, tabs) = seed_workspace(state, 1).await;
    let id = format!("pt-{}", &uuid::Uuid::new_v4().simple().to_string()[..12]);
    let block = seed_agent_block(state, &tabs[0], &id).await;
    dispatch_apply(state, Command::ParkBlock { tab_id: tabs[0].clone(), block_id: block.clone() }).await;
    let meta: MetaMapType =
        serde_json::from_value(serde_json::json!({ "controller": "subprocess", "agentProvider": "claude", "agentName": id })).unwrap();
    crate::server::service::update_object_meta(&state.mstore, &format!("block:{block}"), &meta).unwrap();
    (id, block)
}

/// What a restart does for it: its controller is made again, which starts nothing.
fn resync(state: &AppState, block_id: &str) {
    let block = state.mstore.must_get::<Block>(block_id).unwrap();
    blockcontroller::resync_controller(
        &block,
        "",
        None,
        true,
        true,
        Some(state.broker.clone()),
        Some(state.event_bus.clone()),
        Some(state.mstore.clone()),
        Some(state.filestore.clone()),
        Some(state.id_store.clone()),
        Some(state.identity_store.clone()),
        state.mstore.shared_agent_registry(),
        state.boot_id.clone(),
        &state.auth_key,
        Some(state.config_watcher.clone()),
    )
    .unwrap();
}

fn forget(state: &AppState, block_id: &str) {
    blockcontroller::delete_controller(block_id);
    state.reactive_handler.unregister_block(block_id);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_parked_per_turn_agent_takes_messages_once_its_controller_is_made() {
    let state = test_state();
    let (id, block) = parked(&state).await;
    set_desired(&state.mstore, &block, DESIRED_RUNNING);
    assert_eq!(state.reactive_handler.block_for_uid(&id), None, "no controller yet");

    resync(&state, &block);
    assert_eq!(state.reactive_handler.block_for_uid(&id).as_deref(), Some(block.as_str()));
    assert!(state.reactive_handler.has_live_name(&id), "a message by name reaches it");
    forget(&state, &block);
}

/// One that was stopped is not registered: a message to it is held and starts it, as before. A start records it running.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_stopped_one_is_registered_only_when_it_is_recorded_running() {
    let state = test_state();
    let (id, block) = parked(&state).await;
    set_desired(&state.mstore, &block, DESIRED_STOPPED);
    resync(&state, &block);
    assert_eq!(state.reactive_handler.block_for_uid(&id), None);

    set_desired(&state.mstore, &block, DESIRED_RUNNING);
    assert_eq!(state.reactive_handler.block_for_uid(&id).as_deref(), Some(block.as_str()));
    forget(&state, &block);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_agent_registered_on_another_pane_stays_there() {
    let state = test_state();
    let (id, block) = parked(&state).await;
    let other = format!("{block}-other");
    state.reactive_handler.register_agent_full(&id, &other, None, 1, Some(&id), Some(&id), "test.parked").unwrap();

    set_desired(&state.mstore, &block, DESIRED_RUNNING);
    resync(&state, &block);
    assert_eq!(state.reactive_handler.block_for_uid(&id).as_deref(), Some(other.as_str()));
    state.reactive_handler.unregister_block(&other);
    forget(&state, &block);
}

/// The waiting registration and the first turn's are one: the same uid and names, also for a template agent, whose pane's
/// `agentId` names the template while its row has an id of its own.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_first_turn_registers_it_as_it_was_registered_while_waiting() {
    let state = test_state();
    let tag = uuid::Uuid::new_v4().simple().to_string()[..12].to_string();
    let (template, row, name) = (format!("tpl-{tag}"), format!("row-{tag}"), format!("Waits{tag}"));
    let (_ws, tabs) = seed_workspace(&state, 1).await;
    let meta = serde_json::json!({ "view": "agent", "agentId": template, "agentInstanceId": row });
    let block = seed_block(&state, &tabs[0], meta).await;
    let mut def: AgentDefinition = serde_json::from_value(serde_json::json!({
        "id": template, "slug": template, "name": template, "icon": "robot", "provider": "claude", "description": "",
        "created_at": 1, "is_seeded": 1,
    }))
    .unwrap();
    state.mstore.agent_def_insert(&mut def).unwrap();
    let launch = AgentInstance { session_id: "sess".to_string(), ..test_agent_instance(&row, &template, &block, 1000) };
    state.mstore.instance_create(&launch).unwrap();
    let meta: MetaMapType =
        serde_json::from_value(serde_json::json!({ "controller": "subprocess", "agentProvider": "claude", "agentName": name })).unwrap();
    crate::server::service::update_object_meta(&state.mstore, &format!("block:{block}"), &meta).unwrap();

    set_desired(&state.mstore, &block, DESIRED_RUNNING);
    resync(&state, &block);
    // What a turn's spawn env carries: the uid and the slug of this row.
    let identity = persisted_agent_identity(&state.mstore, &block).unwrap();
    assert_eq!(identity.uid, row);
    assert_eq!(state.reactive_handler.block_for_uid(&row).as_deref(), Some(block.as_str()));
    let waiting_names = state.reactive_handler.names_for_block(&block);
    assert_eq!(waiting_names.len(), 2, "its name and its slug: {waiting_names:?}");

    let stored = state.mstore.must_get::<Block>(&block).unwrap();
    register_turn_agent(&stored, &block, &state.local_web_url, identity.slug.as_deref(), Some(&identity.uid));
    assert_eq!(state.reactive_handler.names_for_block(&block), waiting_names);
    assert_eq!(state.reactive_handler.block_for_uid(&row).as_deref(), Some(block.as_str()));
    assert_eq!(state.reactive_handler.block_for_uid(&template), None);
    forget(&state, &block);
}
