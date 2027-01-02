// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! A closed window's agents keep running: its close parks their blocks (`agents:always_available`),
//! the closed window's record names them, and reopening it puts them back in their tabs.

use agentmux_common::ipc::Command;
use agentmux_common::{LayoutNode, LayoutNodeData};
use serde_json::json;

use super::*;
use crate::backend::agent_state::test_support::register_stub;
use crate::backend::blockcontroller::{self, BLOCK_CONTROLLER_PERSISTENT, STATUS_RUNNING};
use crate::persist_subscriber::parked::{PARKED_FROM_TAB_META_KEY, PARKED_META_KEY};
use crate::sagas::park_agents_tests::{in_tab, seed_agent_block, set_always_available};
use crate::server::service::reducer_helpers::dispatch_to_reducer;
use super::tests::{add_user_pane, block_ids, close, closed_ids, fresh_state, open_window, rpc};
use crate::server::service::session_windows::set_client_meta;
use crate::server::service::user_workspace;

/// The first tab of workspace `ws_id`.
fn first_tab(state: &AppState, ws_id: &str) -> String {
    let ws = state.mstore.get::<Workspace>(ws_id).unwrap().unwrap();
    ws.tabids.iter().chain(ws.pinnedtabids.iter()).next().unwrap().clone()
}

/// A window beside the main one, with a terminal and an agent running in it.
struct TwoWindows {
    state: AppState,
    other: crate::backend::obj::Window,
    tab: String,
    agent: String,
}

async fn window_with_an_agent(id: &str, with_terminal: bool) -> TwoWindows {
    let state = fresh_state().await;
    set_always_available(&state, true);
    let _main = open_window(&state, "main", false).await;
    let other = open_window(&state, "window-2", false).await;
    let tab = first_tab(&state, &other.workspaceid);
    if with_terminal {
        add_user_pane(&state, &other.workspaceid, "term").await;
    }
    let agent = seed_agent_block(&state, &tab, id).await;
    register_stub(&agent, BLOCK_CONTROLLER_PERSISTENT, STATUS_RUNNING, false);
    TwoWindows { state, other, tab, agent }
}

fn parked_meta(state: &AppState, block_id: &str) -> (bool, String) {
    let block = state.mstore.get::<Block>(block_id).unwrap().unwrap();
    (
        crate::backend::obj::meta_get_bool(&block.meta, PARKED_META_KEY, false),
        crate::backend::obj::meta_get_string(&block.meta, PARKED_FROM_TAB_META_KEY, ""),
    )
}

#[tokio::test]
async fn closing_a_window_parks_its_agents_and_reopening_it_puts_them_back() {
    let t = window_with_an_agent("ag-win", true).await;
    let state = &t.state;

    close(state, &t.other.oid).await;

    assert_eq!(closed_ids(state), vec![t.other.workspaceid.clone()]);
    assert_eq!(in_tab(state, &t.agent).await.as_deref(), Some(""), "the agent is parked, in no tab");
    assert_eq!(parked_meta(state, &t.agent), (true, t.tab.clone()), "and remembers its tab");
    assert!(blockcontroller::get_controller(&t.agent).is_some(), "its process is not stopped");
    let entry = entries(&state.mstore).into_iter().next().unwrap();
    assert_eq!(parked_of(&entry), vec![t.agent.clone()], "the closed window names it");

    let ret = rpc(state, "TakeClosedWindow", vec![json!(t.other.workspaceid)]).await;
    assert!(ret.success, "{:?}", ret.error);
    assert_eq!(in_tab(state, &t.agent).await.as_deref(), Some(t.tab.as_str()), "back in its tab");
    assert!(block_ids(state, &t.other.workspaceid).contains(&t.agent));
    assert!(!parked_meta(state, &t.agent).0, "no longer parked");
}

/// Parking takes a window's agents out of its tabs: it is still a closed window with the same tabs and
/// panes, and its agents counted.
#[tokio::test]
async fn a_closed_window_is_listed_with_its_parked_agents_counted() {
    let t = window_with_an_agent("ag-only", false).await;
    let state = &t.state;
    let panes = block_ids(state, &t.other.workspaceid).len();
    assert!(panes > 0);
    let mut named = state.mstore.get::<Block>(&t.agent).unwrap().unwrap();
    named.meta.insert("frame:title".to_string(), json!("Kira"));
    state.mstore.update(&mut named).unwrap();

    close(state, &t.other.oid).await;

    assert_eq!(in_tab(state, &t.agent).await.as_deref(), Some(""));
    let listed = rpc(state, "ListClosedWindows", vec![]).await.data.unwrap();
    assert_eq!(listed.as_array().unwrap().len(), 1, "{listed}");
    assert_eq!(listed[0]["workspaceid"], json!(t.other.workspaceid));
    assert_eq!(listed[0]["tabs"], 1);
    assert_eq!(listed[0]["panes"], json!(panes), "the parked agent is still one of its panes");
    assert_eq!(listed[0]["agents"], json!(["ag-only"]));
    assert_eq!(listed[0]["running"], 1, "its agent keeps running");
    assert_eq!(listed[0]["first"]["title"], "Kira", "the parked agent names it");

    assert!(rpc(state, "TakeClosedWindow", vec![json!(t.other.workspaceid)]).await.success);
    assert_eq!(in_tab(state, &t.agent).await.as_deref(), Some(t.tab.as_str()));
}

#[tokio::test]
async fn with_the_setting_off_a_closed_windows_agents_stay_in_its_tabs_as_before() {
    let t = window_with_an_agent("ag-off", true).await;
    set_always_available(&t.state, false);

    close(&t.state, &t.other.oid).await;

    assert_eq!(in_tab(&t.state, &t.agent).await.as_deref(), Some(t.tab.as_str()), "kept in the window, not parked");
    assert!(parked_of(&entries(&t.state.mstore).into_iter().next().unwrap()).is_empty());
}

/// The close that ends the session reopens with its panes, so its agents stop there as before.
#[tokio::test]
async fn closing_the_last_window_does_not_park_its_agents() {
    let state = fresh_state().await;
    set_always_available(&state, true);
    let only = open_window(&state, "main", false).await;
    let tab = first_tab(&state, &only.workspaceid);
    add_user_pane(&state, &only.workspaceid, "term").await;
    let agent = seed_agent_block(&state, &tab, "ag-last").await;

    close(&state, &only.oid).await;

    assert_eq!(in_tab(&state, &agent).await.as_deref(), Some(tab.as_str()));
}

/// An agent opened somewhere else while its window was closed stays where it is; the closed window's
/// layout drops its leaf so the window doesn't show the agent twice.
#[tokio::test]
async fn an_agent_opened_elsewhere_is_not_brought_back_and_its_leaf_goes() {
    let t = window_with_an_agent("ag-moved", true).await;
    let state = &t.state;
    let leaf = LayoutNode {
        id: "leaf-agent".into(),
        data: Some(LayoutNodeData { block_id: t.agent.clone(), ..Default::default() }),
        ..Default::default()
    };
    dispatch_to_reducer(
        state,
        Command::LayoutSetTree { tab_id: t.tab.clone(), new_tree: Some(leaf), correlation_id: String::new(), slices: None },
    )
    .await;
    let has_leaf = |state: &AppState| {
        let tab = t.tab.clone();
        let agent = t.agent.clone();
        let state = state.clone();
        async move {
            state
                .srv_state
                .lock()
                .await
                .tabs
                .get(&tab)
                .and_then(|t| t.rootnode.as_ref())
                .is_some_and(|root| crate::backend::layout::find_leaf_containing_block(root, &agent).is_some())
        }
    };
    assert!(has_leaf(state).await, "the tree holds the agent's leaf");

    close(state, &t.other.oid).await;
    assert!(has_leaf(state).await, "parking leaves the layout alone");

    // The agent is opened in the main window's tab meanwhile.
    let main_tab = first_tab(state, &client(&state.mstore).unwrap().windowids.first().map(|w| state.mstore.get::<Window>(w).unwrap().unwrap().workspaceid).unwrap());
    crate::sagas::park_agents_tests::dispatch_apply(
        state,
        Command::AttachBlock { block_id: t.agent.clone(), dst_tab_id: main_tab.clone(), dst_index: 0 },
    )
    .await;

    assert!(rpc(state, "TakeClosedWindow", vec![json!(t.other.workspaceid)]).await.success);
    assert_eq!(in_tab(state, &t.agent).await.as_deref(), Some(main_tab.as_str()), "it stays where it was opened");
    assert!(!has_leaf(state).await, "and the reopened window doesn't hold its leaf");
}

/// The list says an agent keeps running only when its block is parked: not for a window closed with the
/// setting off, which still has the agent in its layout.
#[tokio::test]
async fn a_closed_window_whose_agents_were_not_parked_lists_none_as_running() {
    let t = window_with_an_agent("ag-stopped", true).await;
    set_always_available(&t.state, false);

    close(&t.state, &t.other.oid).await;

    let listed = rpc(&t.state, "ListClosedWindows", vec![]).await.data.unwrap();
    assert_eq!(listed[0]["agents"], json!(["ag-stopped"]), "it is in the layout");
    assert_eq!(listed[0]["running"], 0, "but nothing keeps running");
}

/// Everything but the agent is gone from the window's tabs.
async fn leave_only_the_agent(t: &TwoWindows) {
    for block_id in block_ids(&t.state, &t.other.workspaceid) {
        if block_id != t.agent {
            crate::sagas::park_agents_tests::dispatch_apply(&t.state, Command::DeleteBlock { tab_id: t.tab.clone(), block_id }).await;
        }
    }
    assert_eq!(block_ids(&t.state, &t.other.workspaceid), vec![t.agent.clone()]);
}

/// A window of agents only has no block in any tab once they are parked. It is still a closed window, in
/// the list and in the saved record, and a cold start keeps it and its parked agents: reopening it then
/// puts them back.
#[tokio::test]
async fn a_window_of_only_agents_survives_a_restart_with_its_agents() {
    let t = window_with_an_agent("ag-solo", false).await;
    let state = &t.state;
    leave_only_the_agent(&t).await;

    close(state, &t.other.oid).await;
    assert_eq!(in_tab(state, &t.agent).await.as_deref(), Some(""), "parked");
    let listed = rpc(state, "ListClosedWindows", vec![]).await.data.unwrap();
    assert_eq!(listed.as_array().unwrap().len(), 1, "still listed with no block in its tabs: {listed}");
    assert_eq!((listed[0]["tabs"].as_u64(), listed[0]["panes"].as_u64(), listed[0]["running"].as_u64()), (Some(1), Some(1), Some(1)));

    // The saved record keeps it, parked list included.
    assert_eq!(crate::server::service::user_workspace::save_now(&state.mstore), crate::server::service::user_workspace::Saved::Written);
    let closed: Vec<Value> = crate::server::service::session_windows::windows_of(&saved_record_of(state))
        .into_iter()
        .filter(|w| is_closed(w))
        .collect();
    assert_eq!(closed.len(), 1, "{closed:?}");
    assert_eq!(parked_of(&closed[0]), vec![t.agent.clone()]);

    // A cold start lists it again from the record, with its agents named.
    let record = saved_record_of(state);
    set_client_meta(&state.mstore, CLOSED_META_KEY, None);
    assert!(closed_ids(state).is_empty());
    let main_ws = user_workspace::current_id(&state.mstore).unwrap();
    let kept = restore_closed(state, &record, &main_ws, &HashSet::new()).await;
    assert_eq!(kept, 1);
    assert_eq!(closed_ids(state), vec![t.other.workspaceid.clone()]);
    assert_eq!(parked_of(&entries(&state.mstore).into_iter().next().unwrap()), vec![t.agent.clone()]);
    assert_eq!(state.mstore.get_all::<Workspace>().unwrap().len(), 2, "no rebuilt copy beside the kept one");

    assert!(rpc(state, "TakeClosedWindow", vec![json!(t.other.workspaceid)]).await.success);
    assert_eq!(in_tab(state, &t.agent).await.as_deref(), Some(t.tab.as_str()));
}

/// A cold start of a window that has other panes too keeps its parked agents the same way.
#[tokio::test]
async fn a_cold_start_keeps_the_parked_agents_of_a_closed_window() {
    let t = window_with_an_agent("ag-cold", true).await;
    let state = &t.state;
    close(state, &t.other.oid).await;
    assert_eq!(crate::server::service::user_workspace::save_now(&state.mstore), crate::server::service::user_workspace::Saved::Written);
    let record = saved_record_of(state);
    set_client_meta(&state.mstore, CLOSED_META_KEY, None);

    let main_ws = user_workspace::current_id(&state.mstore).unwrap();
    assert_eq!(restore_closed(state, &record, &main_ws, &HashSet::new()).await, 1);

    assert_eq!(parked_of(&entries(&state.mstore).into_iter().next().unwrap()), vec![t.agent.clone()]);
    let listed = rpc(state, "ListClosedWindows", vec![]).await.data.unwrap();
    assert_eq!(listed[0]["running"], 1);
    assert!(rpc(state, "TakeClosedWindow", vec![json!(t.other.workspaceid)]).await.success);
    assert_eq!(in_tab(state, &t.agent).await.as_deref(), Some(t.tab.as_str()), "back in its tab after the restart");
}

/// The open workspace's saved record.
fn saved_record_of(state: &AppState) -> Value {
    let id = user_workspace::current_id(&state.mstore).unwrap();
    let row = state.mstore.user_workspace_get(&id).unwrap().unwrap();
    serde_json::from_str(&row.record.expect("the workspace was saved")).unwrap()
}

/// The entry stays listed until the window shows, so a reopen can be tried again: the agent that came back
/// the first time keeps its place in the layout the second time.
#[tokio::test]
async fn trying_the_reopen_again_leaves_the_agents_that_are_back_in_place() {
    let t = window_with_an_agent("ag-retry", true).await;
    let state = &t.state;
    let leaf = LayoutNode {
        id: "leaf-retry".into(),
        data: Some(LayoutNodeData { block_id: t.agent.clone(), ..Default::default() }),
        ..Default::default()
    };
    dispatch_to_reducer(
        state,
        Command::LayoutSetTree { tab_id: t.tab.clone(), new_tree: Some(leaf), correlation_id: String::new(), slices: None },
    )
    .await;

    close(state, &t.other.oid).await;
    assert!(rpc(state, "TakeClosedWindow", vec![json!(t.other.workspaceid)]).await.success);
    // A second take while it opens is refused; the host that could not open the window releases it first.
    assert!(!rpc(state, "TakeClosedWindow", vec![json!(t.other.workspaceid)]).await.success, "already opening");
    assert!(rpc(state, "ReleaseClosedWindow", vec![json!(t.other.workspaceid)]).await.success);
    assert!(rpc(state, "TakeClosedWindow", vec![json!(t.other.workspaceid)]).await.success, "tried again");

    assert_eq!(in_tab(state, &t.agent).await.as_deref(), Some(t.tab.as_str()));
    let has_leaf = state
        .srv_state
        .lock()
        .await
        .tabs
        .get(&t.tab)
        .and_then(|tab| tab.rootnode.as_ref())
        .is_some_and(|root| crate::backend::layout::find_leaf_containing_block(root, &t.agent).is_some());
    assert!(has_leaf, "its pane is still in the layout");
}

/// A workspace switch closes the open workspace like a window close does as far as its agents go: they
/// are parked and keep running, the saved record of the workspace names them, and switching back puts
/// the same agents on the same blocks in their tabs.
#[tokio::test]
async fn switching_workspace_parks_its_agents_and_switching_back_puts_them_back() {
    use crate::server::service::user_workspace_switch::{tests::workspace_rpc, wait_for_switch};
    let state = fresh_state().await;
    set_always_available(&state, true);
    let main = open_window(&state, "main", false).await;
    add_user_pane(&state, &main.workspaceid, "term").await;
    let tab = first_tab(&state, &main.workspaceid);
    let agent = seed_agent_block(&state, &tab, "ag-switch").await;
    register_stub(&agent, BLOCK_CONTROLLER_PERSISTENT, STATUS_RUNNING, false);
    let default_id = user_workspace::current_id(&state.mstore).unwrap();

    let ret = workspace_rpc(&state, "CreateUserWorkspace", vec![json!("Workspace 2"), json!(main.oid)]).await;
    assert!(ret.success, "{:?}", ret.error);
    wait_for_switch().await;

    assert_eq!(in_tab(&state, &agent).await.as_deref(), Some(""), "the agent is parked, in no tab");
    assert_eq!(parked_meta(&state, &agent), (true, tab.clone()));
    assert!(blockcontroller::get_controller(&agent).is_some(), "the switch did not stop its process");
    let left: Value = serde_json::from_str(&state.mstore.user_workspace_get(&default_id).unwrap().unwrap().record.unwrap()).unwrap();
    let entry = crate::server::service::session_windows::windows_of(&left)
        .into_iter()
        .find(|w| workspace_of(w) == Some(main.workspaceid.as_str()))
        .expect("the left workspace's record holds the window");
    assert_eq!(parked_of(&entry), vec![agent.clone()], "the record names the parked agent");

    let ret = workspace_rpc(&state, "SwitchUserWorkspace", vec![json!(default_id), json!(main.oid)]).await;
    assert!(ret.success, "{:?}", ret.error);
    wait_for_switch().await;

    assert_eq!(in_tab(&state, &agent).await.as_deref(), Some(tab.as_str()), "back in its tab");
    assert!(block_ids(&state, &main.workspaceid).contains(&agent), "on the same block");
    assert!(!parked_meta(&state, &agent).0, "no longer parked");
    assert!(blockcontroller::get_controller(&agent).is_some(), "still running");
}

/// A window that holds nothing but an agent: its tab is empty while the agent is parked, and it is still the window that comes back.
#[tokio::test]
async fn switching_back_to_a_window_with_only_an_agent_brings_back_that_window() {
    use crate::server::service::user_workspace_switch::{tests::workspace_rpc, wait_for_switch};
    let state = fresh_state().await;
    set_always_available(&state, true);
    let main = open_window(&state, "main", false).await;
    let tab = first_tab(&state, &main.workspaceid);
    let agent = seed_agent_block(&state, &tab, "ag-alone").await;
    for block in block_ids(&state, &main.workspaceid).into_iter().filter(|b| *b != agent) {
        crate::sagas::park_agents_tests::dispatch_apply(&state, Command::DeleteBlock { tab_id: tab.clone(), block_id: block }).await;
    }
    assert_eq!(block_ids(&state, &main.workspaceid), vec![agent.clone()], "nothing but the agent");
    register_stub(&agent, BLOCK_CONTROLLER_PERSISTENT, STATUS_RUNNING, false);
    let default_id = user_workspace::current_id(&state.mstore).unwrap();

    let ret = workspace_rpc(&state, "CreateUserWorkspace", vec![json!("Workspace 2"), json!(main.oid)]).await;
    assert!(ret.success, "{:?}", ret.error);
    wait_for_switch().await;
    assert_eq!(parked_meta(&state, &agent), (true, tab.clone()));

    let ret = workspace_rpc(&state, "SwitchUserWorkspace", vec![json!(default_id), json!(main.oid)]).await;
    assert!(ret.success, "{:?}", ret.error);
    wait_for_switch().await;

    assert_eq!(in_tab(&state, &agent).await.as_deref(), Some(tab.as_str()), "back in its tab");
    assert!(!parked_meta(&state, &agent).0, "no longer parked");
    let shown = state.mstore.get::<crate::backend::obj::Window>(&main.oid).unwrap().unwrap().workspaceid;
    assert_eq!(shown, main.workspaceid, "the window shows what it showed before, not a copy");
}

/// The parked agent of such a window is gone: nothing can go back into its tabs, so they are not reused.
#[tokio::test]
async fn a_window_whose_only_agent_is_gone_has_nothing_to_go_back() {
    use crate::sagas::park_agents::any_can_go_back;
    let t = window_with_an_agent("ag-gone", false).await;
    let ws = &t.other.workspaceid;
    let parked = vec![t.agent.clone()];
    assert!(!any_can_go_back(&t.state.mstore, ws, &parked), "it is in its tab, not parked");
    close(&t.state, &t.other.oid).await;
    assert!(any_can_go_back(&t.state.mstore, ws, &parked));
    assert!(!any_can_go_back(&t.state.mstore, "another-workspace", &parked));
    t.state.mstore.delete::<Block>(&t.agent).unwrap();
    assert!(!any_can_go_back(&t.state.mstore, ws, &parked));
}

/// With the setting off a switch parks nothing, as before.
#[tokio::test]
async fn with_the_setting_off_a_switch_parks_no_agent() {
    use crate::server::service::user_workspace_switch::{tests::workspace_rpc, wait_for_switch};
    let state = fresh_state().await;
    set_always_available(&state, false);
    let main = open_window(&state, "main", false).await;
    add_user_pane(&state, &main.workspaceid, "term").await;
    let tab = first_tab(&state, &main.workspaceid);
    let agent = seed_agent_block(&state, &tab, "ag-off-switch").await;

    let ret = workspace_rpc(&state, "CreateUserWorkspace", vec![json!("Workspace 2"), json!(main.oid)]).await;
    assert!(ret.success, "{:?}", ret.error);
    wait_for_switch().await;

    assert_eq!(in_tab(&state, &agent).await.as_deref(), Some(tab.as_str()), "left in its tab, not parked");
}

/// Notes which way it was shut down.
struct Remote(String, std::sync::Arc<std::sync::Mutex<Vec<&'static str>>>);

impl blockcontroller::Controller for Remote {
    fn start(&self, _: crate::backend::obj::MetaMapType, _: Option<Value>, _: bool) -> Result<(), String> {
        Ok(())
    }
    fn stop(&self, _: bool, _: &str) -> Result<(), String> {
        Ok(())
    }
    fn shutdown(&self, _: std::time::Instant) -> blockcontroller::ShutdownFuture {
        self.1.lock().unwrap().push("ended");
        Box::pin(async { blockcontroller::StopOutcome::Stopped })
    }
    fn shutdown_keeping(&self, _: std::time::Instant) -> blockcontroller::ShutdownFuture {
        self.1.lock().unwrap().push("kept");
        Box::pin(async { blockcontroller::StopOutcome::Stopped })
    }
    fn get_runtime_status(&self) -> blockcontroller::BlockControllerRuntimeStatus {
        blockcontroller::BlockControllerRuntimeStatus { blockid: self.0.clone(), ..Default::default() }
    }
    fn send_input(&self, _: blockcontroller::BlockInputUnion, _: Option<u64>) -> Result<(), String> {
        Ok(())
    }
    fn controller_type(&self) -> &str {
        "shell"
    }
    fn block_id(&self) -> &str {
        &self.0
    }
    fn as_any(&self) -> &dyn std::any::Any {
        self
    }
}

/// Closing a window that stays listed, the last window (a quit), and one that is removed: only the last ends what a
/// terminal holds on another computer.
#[tokio::test]
async fn a_kept_window_leaves_its_remote_sessions_and_a_removed_one_ends_them() {
    let state = fresh_state().await;
    let main = open_window(&state, "main", false).await;
    let (listed, removed) = (open_window(&state, "window-2", false).await, open_window(&state, "window-3", false).await);
    let mut how = Vec::new();
    for w in [&listed, &removed, &main] {
        let term = add_user_pane(&state, &w.workspaceid, "term").await;
        let seen = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        blockcontroller::register_controller(&term, std::sync::Arc::new(Remote(term.clone(), seen.clone())));
        how.push(seen);
    }
    assert!(rpc(&state, "DiscardWorkspaceOnClose", vec![json!(removed.oid)]).await.success);

    for w in [&listed, &removed, &main] {
        close(&state, &w.oid).await;
    }

    let how: Vec<Vec<&str>> = how.iter().map(|h| h.lock().unwrap().clone()).collect();
    assert_eq!(how, vec![vec!["kept"], vec!["ended"], vec!["kept"]], "listed, removed, last");
}
