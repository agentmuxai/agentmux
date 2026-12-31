// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// Tests of `agent_attach`: `agent.open` and a start for an agent that already has a block.

use super::*;
use crate::sagas::park_agents_tests::{dispatch_apply, in_tab, seed_agent_block, seed_workspace, set_always_available};
use agentmux_common::ipc::Command;

fn open_cmd(agent: &str, tab: Option<&str>) -> CommandAgentOpenData {
    CommandAgentOpenData {
        agent_id: agent.to_string(),
        tab_id: tab.map(str::to_string),
        split_direction: None,
        split_reference_block_id: None,
        focus: Some(false),
        into_block_id: None,
    }
}

/// The agent's block, parked in no tab.
async fn parked_agent(state: &AppState, agent: &str) -> (String, Vec<String>) {
    let (_ws, tabs) = seed_workspace(state, 2).await;
    let block = seed_agent_block(state, &tabs[0], agent).await;
    dispatch_apply(state, Command::ParkBlock { tab_id: tabs[0].clone(), block_id: block.clone() }).await;
    assert_eq!(in_tab(state, &block).await.as_deref(), Some(""));
    (block, tabs)
}

fn blocks_of(state: &AppState, agent: &str) -> Vec<String> {
    state
        .mstore
        .get_all::<Block>()
        .unwrap()
        .into_iter()
        .filter(|b| obj::meta_get_string(&b.meta, "agentId", "") == agent)
        .map(|b| b.oid)
        .collect()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn opening_an_agent_with_a_parked_block_attaches_it_and_makes_no_second_block() {
    let state = crate::server::tests::test_state();
    let (block, tabs) = parked_agent(&state, "ag-open").await;

    let opened = open_agent_impl(&state, open_cmd("ag-open", Some(&tabs[1]))).await.unwrap();

    assert_eq!((opened.block_id.as_str(), opened.tab_id.as_str(), opened.created), (block.as_str(), tabs[1].as_str(), false));
    assert_eq!(blocks_of(&state, "ag-open"), vec![block.clone()], "still one block for the agent");
    assert_eq!(in_tab(&state, &block).await.as_deref(), Some(tabs[1].as_str()), "shown in the tab it was opened in");
    let stored = state.mstore.get::<Block>(&block).unwrap().unwrap();
    assert!(!obj::meta_get_bool(&stored.meta, crate::persist_subscriber::parked::PARKED_META_KEY, false));
    assert_eq!(agent_attach::desired_of(&stored).as_deref(), Some("running"));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn opening_an_agent_shown_in_another_tab_focuses_that_pane_with_the_setting_on() {
    let state = crate::server::tests::test_state();
    set_always_available(&state, true);
    let (_ws, tabs) = seed_workspace(&state, 2).await;
    let block = seed_agent_block(&state, &tabs[0], "ag-shown").await;

    let opened = open_agent_impl(&state, open_cmd("ag-shown", Some(&tabs[1]))).await.unwrap();

    assert_eq!((opened.block_id.as_str(), opened.tab_id.as_str(), opened.created), (block.as_str(), tabs[0].as_str(), false));
    assert_eq!(blocks_of(&state, "ag-shown"), vec![block.clone()], "no second block in the other tab");
    assert_eq!(in_tab(&state, &block).await.as_deref(), Some(tabs[0].as_str()));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_start_leaves_a_parked_block_parked_and_wants_it_running() {
    let state = crate::server::tests::test_state();
    let (block, _tabs) = parked_agent(&state, "ag-start").await;

    let started = agent_attach::start_agent(&state, "ag-start").await.unwrap();

    assert_eq!(started, block);
    assert_eq!(in_tab(&state, &block).await.as_deref(), Some(""), "no pane was made");
    let stored = state.mstore.get::<Block>(&block).unwrap().unwrap();
    assert_eq!(agent_attach::desired_of(&stored).as_deref(), Some("running"));
    assert!(obj::meta_get_bool(&stored.meta, crate::persist_subscriber::parked::PARKED_META_KEY, false));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_pane_being_filled_in_never_takes_a_block_from_elsewhere() {
    let state = crate::server::tests::test_state();
    let (block, tabs) = parked_agent(&state, "ag-fill").await;
    let agent = state.mstore.agent_def_get("ag-fill").unwrap().unwrap();
    let provider = providers::get_provider("claude").unwrap();

    let reused = agent_attach::reuse_existing_pane(&state, &agent, provider, &open_cmd("ag-fill", Some(&tabs[1])), &tabs[1], false, Some("placeholder"))
        .await
        .unwrap()
        .expect("the agent's own block is returned, not a second one made");

    assert_eq!((reused.block_id.as_str(), reused.tab_id.as_str(), reused.created), (block.as_str(), "", false));
    assert_eq!(in_tab(&state, &block).await.as_deref(), Some(""), "the parked block was not attached to the placeholder's tab");
}

#[test]
fn a_container_agents_pane_runs_a_subprocess_controller_whatever_its_provider_defaults_to() {
    let provider = providers::get_provider("claude").unwrap();
    let def = |agent_type: &str| crate::backend::storage::agents::test_agent_def("a1", "A One", "claude", agent_type, 1, "");
    assert_eq!(agent_attach::controller_type_of(&def("container"), provider), "subprocess");
    assert_eq!(agent_attach::controller_type_of(&def("host"), provider), provider.controller_type_str());
}

/// A restart of a container ACP harness (Swarm Stop, then Start) resynced it as a subprocess agent: the harness then ran as a
/// per-turn exec and died at once ("Pipe transport is for pipes/sockets only").
#[test]
fn a_container_acp_harness_keeps_the_acp_controller_when_its_pane_is_resynced() {
    let hermes = providers::get_provider("hermes").unwrap();
    let def = |provider: &str, agent_type: &str| crate::backend::storage::agents::test_agent_def("a1", "A One", provider, agent_type, 1, "");
    assert_eq!(agent_attach::controller_type_of(&def("hermes", "container"), hermes), "acp");
    assert_eq!(agent_attach::controller_type_of(&def("hermes", "host"), hermes), hermes.controller_type_str());
    // An ACP harness not yet run in containers (Grok) keeps the per-turn exec path it had.
    let opencode = providers::get_provider("opencode").unwrap();
    assert_eq!(agent_attach::controller_type_of(&def("opencode", "container"), opencode), "acp");
    let other = providers::get_provider("copilot").unwrap();
    assert_eq!(agent_attach::controller_type_of(&def("copilot", "container"), other), "subprocess");
}

#[test]
fn the_desired_state_is_block_meta_and_a_block_without_it_has_none() {
    let mut block = Block::default();
    assert_eq!(agent_attach::desired_of(&block), None);
    block.meta.insert(agent_attach::META_DESIRED.to_string(), serde_json::json!("stopped"));
    assert_eq!(agent_attach::desired_of(&block).as_deref(), Some("stopped"));
}

/// The last workspace deleted leaves the agents' blocks parked and no tab to put a pane in: a start still
/// runs such an agent, and one with no block yet still needs a tab to make it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_start_runs_a_parked_agent_when_no_workspace_is_left() {
    let state = crate::server::tests::test_state();
    set_always_available(&state, true);
    let (ws, tabs) = seed_workspace(&state, 1).await;
    let block = seed_agent_block(&state, &tabs[0], "ag-nows").await;
    crate::sagas::delete_workspace::run(&state, ws).await.unwrap();
    assert_eq!(in_tab(&state, &block).await.as_deref(), Some(""));
    // The store keeps no workspace or tab either, as after the delete persists.
    for ws in state.mstore.get_all::<crate::backend::obj::Workspace>().unwrap() {
        state.mstore.delete::<crate::backend::obj::Workspace>(&ws.oid).unwrap();
    }
    for tab in state.mstore.get_all::<crate::backend::obj::Tab>().unwrap() {
        state.mstore.delete::<crate::backend::obj::Tab>(&tab.oid).unwrap();
    }
    assert!(super::resolve_tab_id(&state.mstore, None).is_err(), "no tab is left");

    let started = agent_attach::start_agent(&state, "ag-nows").await.unwrap();

    assert_eq!(started, block);
    let stored = state.mstore.get::<Block>(&block).unwrap().unwrap();
    assert_eq!(agent_attach::desired_of(&stored).as_deref(), Some("running"));
    assert!(agent_attach::start_agent(&state, "no-such-agent").await.is_err());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_start_of_an_agent_on_a_removed_harness_is_refused_and_leaves_no_block() {
    let state = crate::server::tests::test_state();
    let (_ws, tabs) = seed_workspace(&state, 1).await;
    let mut def: crate::backend::storage::AgentDefinition = serde_json::from_value(serde_json::json!({
        "id": "ag-term", "slug": "ag-term", "name": "ag-term", "icon": "robot", "provider": "aider", "description": "", "created_at": 1,
    }))
    .unwrap();
    state.mstore.agent_def_insert(&mut def).unwrap();
    assert!(!tabs.is_empty());

    let err = agent_attach::start_agent(&state, "ag-term").await.unwrap_err();

    assert!(err.contains("no longer available"), "{err}");
    assert!(blocks_of(&state, "ag-term").is_empty(), "no block was made");
}

/// A controller of the agent's own kind that counts what is asked of it. `status` is its process's.
struct Counting {
    block: String,
    status: &'static str,
    started: std::sync::atomic::AtomicUsize,
    stopped: std::sync::atomic::AtomicUsize,
}

impl Counting {
    /// Registered for `block`, as a window's resync leaves one.
    fn there(block: &str, status: &'static str) -> std::sync::Arc<Self> {
        let ctrl = std::sync::Arc::new(Self { block: block.to_string(), status, started: Default::default(), stopped: Default::default() });
        blockcontroller::register_controller(block, ctrl.clone());
        ctrl
    }

    /// How often it was started and stopped.
    fn asked(&self) -> (usize, usize) {
        use std::sync::atomic::Ordering::SeqCst;
        (self.started.load(SeqCst), self.stopped.load(SeqCst))
    }
}

impl blockcontroller::Controller for Counting {
    fn start(&self, _: obj::MetaMapType, _: Option<serde_json::Value>, _: bool) -> Result<(), String> {
        self.started.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        Ok(())
    }
    fn stop(&self, _: bool, _: &str) -> Result<(), String> {
        self.stopped.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        Ok(())
    }
    fn get_runtime_status(&self) -> blockcontroller::BlockControllerRuntimeStatus {
        blockcontroller::BlockControllerRuntimeStatus {
            blockid: self.block.clone(),
            shellprocstatus: self.status.to_string(),
            shellprocconnname: "local".to_string(),
            ..Default::default()
        }
    }
    fn send_input(&self, _: blockcontroller::BlockInputUnion, _: Option<u64>) -> Result<(), String> {
        Ok(())
    }
    fn controller_type(&self) -> &str {
        "persistent"
    }
    fn block_id(&self) -> &str {
        &self.block
    }
    fn as_any(&self) -> &dyn std::any::Any {
        self
    }
}

/// A window made or restarted the controller before the start got its turn: its process is kept, not killed and started
/// again. One whose process has ended by then is replaced.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_start_keeps_the_process_a_window_started_meanwhile_and_replaces_one_that_had_ended() {
    let state = crate::server::tests::test_state();
    let (_ws, tabs) = seed_workspace(&state, 1).await;
    let provider = providers::get_provider("claude").unwrap();
    assert_eq!(provider.controller_type_str(), "persistent", "the kind `Counting` says it is");
    let is_there = |block: &str| blockcontroller::get_controller(block).is_some_and(|c| c.as_any().is::<Counting>());

    let block = seed_agent_block(&state, &tabs[0], "ag-meanwhile").await;
    let agent = state.mstore.agent_def_get("ag-meanwhile").unwrap().unwrap();
    let start = || agent_attach::start_controller(&state, &agent, provider, &block, "").unwrap();

    let running = Counting::there(&block, blockcontroller::STATUS_RUNNING);
    start();
    assert_eq!(running.asked(), (0, 0), "the window's process is neither killed nor started again");
    assert!(is_there(&block));
    blockcontroller::delete_controller(&block);

    let ended = Counting::there(&block, blockcontroller::STATUS_DONE);
    start();
    assert_eq!(ended.asked(), (0, 1), "one that had ended is replaced");
    assert!(!is_there(&block));
    blockcontroller::delete_controller(&block);
}

/// What the updates a window got for `block` say the agent is wanted to be, oldest first.
fn desired_told(rx: &mut crate::backend::eventbus::WsReceivers, block: &str) -> Vec<String> {
    let oref = format!("block:{block}");
    let mut told = Vec::new();
    while let Ok(frame) = rx.priority.try_recv() {
        if frame["oref"] == oref.as_str() {
            told.extend(frame["data"]["obj"]["meta"]["agent:desired"].as_str().map(str::to_string));
        }
    }
    told
}

/// A pane reads `agent:desired` from its window's copy of the block: a start that only wrote the store
/// left it saying the agent was stopped while the agent ran.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn every_start_of_a_stopped_agent_tells_open_windows_it_is_wanted_running() {
    let state = crate::server::tests::test_state();
    set_always_available(&state, true);
    let (block, tabs) = parked_agent(&state, "ag-tell").await;
    let mut rx = state.event_bus.register_ws("attach-tells", "");
    let stop = || agent_attach::set_desired(&state, &block, agent_attach::DESIRED_STOPPED);
    let running = Some("running".to_string());

    stop();
    agent_attach::start_agent(&state, "ag-tell").await.unwrap();
    assert_eq!(desired_told(&mut rx, &block).pop(), running, "a start with no pane");

    stop();
    open_agent_impl(&state, open_cmd("ag-tell", Some(&tabs[1]))).await.unwrap();
    assert_eq!(desired_told(&mut rx, &block).pop(), running, "an open that attaches the parked block");

    stop();
    open_agent_impl(&state, open_cmd("ag-tell", Some(&tabs[1]))).await.unwrap();
    assert_eq!(desired_told(&mut rx, &block).pop(), running, "an open where the pane already is");

    stop();
    open_agent_impl(&state, open_cmd("ag-tell", Some(&tabs[0]))).await.unwrap();
    assert_eq!(desired_told(&mut rx, &block).pop(), running, "an open from another tab");
}

/// Give the block an environment value that can't be opened here, as after the Vault key is lost: its process is never started.
fn seal_env_shut(state: &AppState, block: &str) {
    let mut stored = state.mstore.must_get::<Block>(block).unwrap();
    stored.meta.insert("cmd:env".to_string(), serde_json::json!({ "MY_TOKEN": "agentmux-sealed-block-env:1:00" }));
    state.mstore.update(&mut stored).unwrap();
}

/// A start whose process was refused answered "started" and wanted the agent running, so nobody learned why it did nothing.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_start_that_is_refused_says_why_and_does_not_want_the_agent_running() {
    let state = crate::server::tests::test_state();
    let (block, _tabs) = parked_agent(&state, "ag-shut").await;
    seal_env_shut(&state, &block);

    let err = agent_attach::start_agent(&state, "ag-shut").await.expect_err("the refusal is the answer");

    assert!(err.contains("MY_TOKEN") && err.contains("Vault key"), "{err}");
    let stored = state.mstore.get::<Block>(&block).unwrap().unwrap();
    assert_eq!(agent_attach::desired_of(&stored), None, "it is not recorded as wanted running");
    assert!(blockcontroller::get_controller(&block).is_none());
    let reachable = crate::backend::reactive::get_global_handler().list_agents().iter().any(|a| a.block_id == block);
    assert!(!reachable, "a message to it must not count as delivered");
    // Asked again, it says so again.
    assert!(agent_attach::start_agent(&state, "ag-shut").await.is_err());
}

/// The same for an open: the agent's pane is shown where it was asked for, and the answer says why it does not run.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_open_that_is_refused_says_why_wherever_the_agents_pane_is() {
    let state = crate::server::tests::test_state();
    let (parked, tabs) = parked_agent(&state, "ag-shut-parked").await;
    let shown = seed_agent_block(&state, &tabs[0], "ag-shut-shown").await;
    for block in [&parked, &shown] {
        seal_env_shut(&state, block);
    }

    // Parked, shown in the tab it is opened in, and shown in another tab.
    for (agent, tab) in [("ag-shut-parked", &tabs[1]), ("ag-shut-shown", &tabs[0]), ("ag-shut-shown", &tabs[1])] {
        let err = open_agent_impl(&state, open_cmd(agent, Some(tab))).await.err().unwrap_or_else(|| panic!("{agent} in {tab}: opened"));
        assert!(err.contains("MY_TOKEN"), "{agent}: {err}");
    }

    assert_eq!(in_tab(&state, &parked).await.as_deref(), Some(tabs[1].as_str()), "the parked pane is shown where it was opened");
    for block in [&parked, &shown] {
        let stored = state.mstore.get::<Block>(block).unwrap().unwrap();
        assert_eq!(agent_attach::desired_of(&stored), None);
    }
}

/// A refused start sends no window a "running": an open pane goes on saying the agent is stopped, which it is.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_refused_start_of_a_stopped_agent_leaves_open_windows_saying_stopped() {
    let state = crate::server::tests::test_state();
    let (block, tabs) = parked_agent(&state, "ag-still").await;
    agent_attach::set_desired(&state, &block, agent_attach::DESIRED_STOPPED);
    seal_env_shut(&state, &block);
    let mut rx = state.event_bus.register_ws("attach-refused", "");

    assert!(agent_attach::start_agent(&state, "ag-still").await.is_err());
    assert!(open_agent_impl(&state, open_cmd("ag-still", Some(&tabs[1]))).await.is_err());

    let told = desired_told(&mut rx, &block);
    assert!(told.iter().all(|d| d == "stopped"), "{told:?}");
    let stored = state.mstore.get::<Block>(&block).unwrap().unwrap();
    assert_eq!(agent_attach::desired_of(&stored).as_deref(), Some("stopped"));
}

/// The same for a stop: the write alone left an open pane with no "Stopped" panel.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_stop_tells_open_windows_the_agent_is_wanted_stopped() {
    let state = crate::server::tests::test_state();
    set_always_available(&state, true);
    let (block, _tabs) = parked_agent(&state, "ag-halt").await;
    agent_attach::start_agent(&state, "ag-halt").await.unwrap();
    let mut rx = state.event_bus.register_ws("stop-tells", "");
    let stopped = Some("stopped".to_string());

    crate::sagas::agent_teardown::stop(&state, &block, true, Some(false)).await.unwrap();
    assert_eq!(desired_told(&mut rx, &block).pop(), stopped, "a stop someone asked for");

    agent_attach::start_agent(&state, "ag-halt").await.unwrap();
    crate::sagas::agent_teardown::stop_by_agentmux(&state, &block, "a test").await.unwrap();
    assert_eq!(desired_told(&mut rx, &block).pop(), stopped, "a stop AgentMux decided");
}

/// A pane's view registers its block with no spawn's number, so no process exit removes that registration.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_stop_agentmux_decides_leaves_no_registration_behind() {
    let state = crate::server::tests::test_state();
    set_always_available(&state, true);
    let (block, _tabs) = parked_agent(&state, "ag-idle").await;
    agent_attach::start_agent(&state, "ag-idle").await.unwrap();
    state.reactive_handler.register_agent_full("ag-idle", &block, None, 0, None, Some("ag-idle"), "test").unwrap();

    crate::sagas::agent_teardown::stop_by_agentmux(&state, &block, "a test").await.unwrap();

    assert!(!state.reactive_handler.has_uid_registration("ag-idle"), "nothing is left to deliver into");
    assert!(crate::server::jekt_start::sleeping_agents(&state).unwrap().contains(&"ag-idle".to_string()), "its names are still answered for");
}
