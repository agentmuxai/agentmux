// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Export… and Import… (SPEC_WORKSPACES_2026_10_23.md §3.2, §4.2): an export
//! holds every window with its state, and imports back as a new workspace; an
//! older layout file imports as one too.

use serde_json::json;

use super::*;
use crate::backend::obj::Window;
use crate::server::service::user_workspace_switch::tests::{
    add_pane, add_pane_with_meta, close, closed_list, fresh_state, open_window, shown_by, views, window_rpc, workspace_rpc,
};
use crate::server::service::user_workspace_switch::wait_for_switch;

fn ctx() -> layout_file::ExportContext {
    layout_file::ExportContext {
        home: None,
        app_version: "0.59.40".into(),
        instance: Some("gr2q7gf5lh6pzfdnurnkvputhm".into()),
        saved_at: "2026-10-23T12:00:00Z".into(),
        include_resume: false,
    }
}

fn trust(dir: &Path) -> ImportTrust {
    ImportTrust { own_instance: None, dirs: vec![dir.to_path_buf()], home: Some(dir.to_path_buf()) }
}

/// Default Workspace with a main window (a terminal added, named "Main") and
/// a closed window holding a files pane. Returns the main window.
async fn workspace_with_a_closed_window(state: &AppState) -> Window {
    let main = open_window(state, "main").await;
    add_pane(state, &main.workspaceid, "term").await;
    let mut row = state.mstore.get::<Window>(&main.oid).unwrap().unwrap();
    row.meta.insert("window:displayname".into(), json!("Main"));
    state.mstore.update(&mut row).unwrap();
    let other = open_window(state, "window-2").await;
    add_pane(state, &other.workspaceid, "files").await;
    close(state, &other.oid).await;
    main
}

#[tokio::test]
async fn export_writes_every_window_with_its_name_and_state() {
    let state = fresh_state().await;
    workspace_with_a_closed_window(&state).await;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("Mine.agentmux-workspace.json");

    let out = export(&state.mstore, &path.to_string_lossy(), &ctx()).unwrap();

    assert_eq!(out["path"], json!(path.to_string_lossy()));
    let doc = layout_file::read_layout_file(&path).unwrap();
    assert_eq!(doc.scope, "workspace");
    assert_eq!(doc.name, "Default Workspace");
    assert_eq!(doc.version, 1, "optional fields: still version 1");
    let states: Vec<(Option<&str>, Option<&str>)> =
        doc.windows.iter().map(|w| (w.name.as_deref(), w.state.as_deref())).collect();
    assert_eq!(states, [(Some("Main"), Some("open")), (None, Some("closed"))]);
    let types = |i: usize| -> Vec<String> {
        doc.windows[i].tabs.iter().flat_map(|t| t.panes.values()).flat_map(|p| p.views.iter()).map(|v| v.view_type.clone()).collect()
    };
    assert!(types(0).contains(&"term".to_string()));
    assert!(types(1).contains(&"files".to_string()));
    let text = std::fs::read_to_string(&path).unwrap();
    assert!(!text.contains("\"resume\""), "no machine-local references unless asked");
}

#[tokio::test]
async fn export_refuses_any_other_file() {
    let state = fresh_state().await;
    workspace_with_a_closed_window(&state).await;
    let dir = tempfile::tempdir().unwrap();
    for bad in ["x.json", "x.agentmux-layout.json"] {
        assert!(export(&state.mstore, &dir.path().join(bad).to_string_lossy(), &ctx()).is_err(), "{bad}");
    }
    assert!(export(&state.mstore, "relative.agentmux-workspace.json", &ctx()).is_err());
}

#[tokio::test]
async fn an_export_imports_back_as_a_new_workspace_and_opens_it() {
    let state = fresh_state().await;
    let main = workspace_with_a_closed_window(&state).await;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("Mine.agentmux-workspace.json");
    export(&state.mstore, &path.to_string_lossy(), &ctx()).unwrap();

    let (switched, notes) = import(&state, &path.to_string_lossy(), None, &main.oid, &trust(dir.path())).await.unwrap();
    wait_for_switch().await;

    assert_eq!(switched.name, "Default Workspace 2", "a name no workspace has");
    assert!(notes.is_empty(), "{notes:?}");
    assert_eq!(current_id(&state.mstore).as_deref(), Some(switched.id.as_str()));
    let shown = shown_by(&state, &main.oid);
    assert_ne!(shown, main.workspaceid, "a new copy, not the exported contents");
    assert_eq!(views(&state, &shown), ["agent", "swarm", "sysinfo", "term"]);
    let named = state.mstore.get::<Window>(&main.oid).unwrap().unwrap();
    assert_eq!(named.meta.get("window:displayname"), Some(&json!("Main")));
    let closed = closed_list(&state);
    assert_eq!(closed.len(), 1, "the closed window stays closed");
    assert!(views(&state, &closed[0]).contains(&"files".to_string()));
    let listed = workspace_rpc(&state, "ListUserWorkspaces", vec![]).await.data.unwrap();
    assert_eq!(listed.as_array().unwrap().len(), 2);
}

#[tokio::test]
async fn an_old_layout_file_imports_as_a_new_workspace_with_fresh_panes() {
    let state = fresh_state().await;
    let main = open_window(&state, "main").await;
    add_pane(&state, &main.workspaceid, "files").await;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("Review setup.agentmux-layout.json");
    let doc = json!({
        "format": "agentmux.layout", "version": 1, "name": "",
        "saved_by": { "app": "agentmux", "app_version": "0.58.0", "instance": "someoneelseaaaaaaaaaaaaaaa" },
        "scope": "window",
        "windows": [{ "active_tab": 0, "tabs": [{
            "name": "Work",
            "root": { "split": "row", "children": [
                { "ratio": 0.5, "node": { "pane": "p1" } },
                { "ratio": 0.5, "node": { "pane": "p2" } }
            ]},
            "panes": {
                "p1": { "views": [{ "type": "term", "config": { "command": "echo", "args": ["hi"] } }] },
                "p2": { "views": [{ "type": "sysinfo" }] }
            }
        }]}]
    });
    std::fs::write(&path, doc.to_string()).unwrap();

    let p = preview(&state.mstore, &path.to_string_lossy(), &trust(dir.path())).unwrap();
    assert_eq!(p["name"], "Review setup", "named after the file");
    assert_eq!(p["trusted"], false);
    assert_eq!((p["windows"].as_u64(), p["closed"].as_u64()), (Some(1), Some(0)));
    assert_eq!(p["commands"], json!(["echo hi"]));

    let (switched, _) = import(&state, &path.to_string_lossy(), None, &main.oid, &trust(dir.path())).await.unwrap();
    wait_for_switch().await;

    assert_eq!(switched.name, "Review setup");
    let shown = shown_by(&state, &main.oid);
    assert_eq!(views(&state, &shown), ["sysinfo", "term"]);
    let ws = state.mstore.get::<crate::backend::obj::Workspace>(&shown).unwrap().unwrap();
    let tab = state.mstore.get::<Tab>(&ws.tabids[0]).unwrap().unwrap();
    assert_eq!(tab.name, "Work");
    let term = tab
        .blockids
        .iter()
        .filter_map(|b| state.mstore.get::<Block>(b).unwrap())
        .find(|b| obj::meta_get_string(&b.meta, "view", "") == "term")
        .unwrap();
    assert_eq!(obj::meta_get_string(&term.meta, "controller", ""), "shell", "an untrusted command is held");
    assert!(closed_list(&state).is_empty());
    // The workspace it left keeps its window.
    assert!(views(&state, &main.workspaceid).contains(&"files".to_string()));
}

#[tokio::test]
async fn import_refuses_a_file_it_cant_read_and_leaves_no_workspace() {
    let state = fresh_state().await;
    let main = open_window(&state, "main").await;
    let dir = tempfile::tempdir().unwrap();
    let bad = dir.path().join("settings.json");
    std::fs::write(&bad, "{}").unwrap();
    assert!(import(&state, &bad.to_string_lossy(), None, &main.oid, &trust(dir.path())).await.is_err());
    let empty = dir.path().join("empty.agentmux-workspace.json");
    std::fs::write(&empty, json!({ "format": "agentmux.layout", "version": 1, "windows": [] }).to_string()).unwrap();
    let err = import(&state, &empty.to_string_lossy(), None, &main.oid, &trust(dir.path())).await.unwrap_err();
    assert!(err.contains("no windows"), "{err}");
    assert_eq!(state.mstore.user_workspace_list().unwrap().len(), 1);
    assert!(window_rpc(&state, "TakeRestoredWindows", vec![]).await.data.unwrap().as_array().unwrap().is_empty());
}

#[test]
fn a_file_with_only_closed_windows_opens_its_first() {
    let tab = layout_file::PlanTab {
        name: "t".into(),
        color: None,
        blocks: vec![json!({ "view": "term" })],
        rootnode: None,
        focused: String::new(),
        magnified: String::new(),
        summary: Vec::new(),
    };
    let window = |closed| layout_file::WindowPlan { name: None, closed, tabs: vec![tab.clone()], active_tab: Some(0) };
    let plan = WorkspacePlan { windows: vec![window(true), window(true)], ..Default::default() };
    let record = import_record(&plan).unwrap();
    let states: Vec<&str> = record["windows"].as_array().unwrap().iter().map(|w| w["state"].as_str().unwrap()).collect();
    assert_eq!(states, ["open", "closed"]);
    assert!(import_record(&WorkspacePlan::default()).is_none());
}

#[test]
fn names_come_from_the_file_and_never_repeat() {
    let doc = |name: &str| layout_file::parse_layout(&json!({ "format": "agentmux.layout", "version": 1, "name": name }).to_string()).unwrap();
    assert_eq!(import_name(&doc(" Ops "), Path::new("/x/a.agentmux-workspace.json")), "Ops");
    assert_eq!(import_name(&doc(""), Path::new("/x/Review.AgentMux-Layout.json")), "Review");
    assert_eq!(import_name(&doc(""), Path::new("/x/.agentmux-workspace.json")), "Imported workspace");
    let store = Store::open_in_memory().unwrap();
    super::super::user_workspace_switch::insert_workspace(&store, "Ops").unwrap();
    super::super::user_workspace_switch::insert_workspace(&store, "ops 2").unwrap();
    assert_eq!(unique_name(&store, "Ops"), "Ops 3");
    assert_eq!(unique_name(&store, "Fresh"), "Fresh");
}

/// The agent panes an import is still waiting to start, across every window it
/// shows or has waiting to open (`start_agents` looks at the same set).
fn unstarted_agent_panes(state: &AppState) -> usize {
    let mut shown = crate::server::service::session_closed::open_workspaces(&state.mstore);
    shown.extend(crate::server::service::session_windows::waiting_workspaces(&state.mstore));
    shown.iter().map(|ws| agent_placeholders(&state.mstore, ws).len()).sum()
}

#[tokio::test]
async fn an_import_starts_the_agents_of_every_window_not_only_the_first() {
    let state = fresh_state().await;
    // With agents kept running (the default) the switch parks the replaced workspace's agents, and
    // opening one of them again attaches its parked block instead of starting it; this test is about
    // the start of the others, so the switch stops them as it does with the setting off.
    crate::sagas::park_agents_tests::set_always_available(&state, false);
    let main = open_window(&state, "main").await;
    let mut windows = vec![main.workspaceid.clone()];
    for i in 2..=4 {
        windows.push(open_window(&state, &format!("window-{i}")).await.workspaceid);
    }
    for (i, ws) in windows.iter().enumerate() {
        let mut def = crate::backend::storage::agents::test_agent_def(&format!("agent{i}"), &format!("Agent{i}"), "claude", "host", 1, "");
        state.mstore.agent_def_insert(&mut def).unwrap();
        add_pane_with_meta(&state, ws, json!({ "view": "agent", "agentId": def.id, "agentName": def.name })).await;
    }
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("Four.agentmux-workspace.json");
    export(&state.mstore, &path.to_string_lossy(), &ctx()).unwrap();

    let (_, notes) = import(&state, &path.to_string_lossy(), None, &main.oid, &trust(dir.path())).await.unwrap();
    wait_for_switch().await;

    // Whether or not a test host can run the agents, each pane must have been tried:
    // a pane that was never tried still waits with its definition.
    assert_eq!(unstarted_agent_panes(&state), notes.len(), "a pane that was never started: {notes:?}");
    assert!(!notes.is_empty() || unstarted_agent_panes(&state) == 0);
}


#[tokio::test]
async fn an_agent_with_a_pane_in_a_shown_window_is_not_opened_again_by_the_import() {
    let state = fresh_state().await;
    let main = open_window(&state, "main").await;
    let mut def = crate::backend::storage::agents::test_agent_def("agent0", "Agent0", "claude", "host", 1, "");
    state.mstore.agent_def_insert(&mut def).unwrap();
    // The agent already has a pane in the window, and the file asks for it again.
    add_pane_with_meta(&state, &main.workspaceid, json!({ "view": "agent", "agentId": def.id, "agentName": def.name })).await;
    add_pane_with_meta(&state, &main.workspaceid, json!({ "view": "agent", layout_file::META_LAYOUT_AGENT: def.id, "agentName": def.name })).await;

    let notes = start_agents(&state).await;

    assert!(notes.iter().any(|n| n.contains("already has a pane") && n.contains("Agent0")), "{notes:?}");
    assert_eq!(agent_panes_of(&state.mstore, &def.id).len(), 1, "no second pane");
}

#[tokio::test]
async fn a_pane_in_the_workspace_an_import_replaced_does_not_block_the_agent() {
    let state = fresh_state().await;
    let main = open_window(&state, "main").await;
    let mut def = crate::backend::storage::agents::test_agent_def("agent0", "Agent0", "claude", "host", 1, "");
    state.mstore.agent_def_insert(&mut def).unwrap();
    // A closed workspace's saved pane: no window shows its tab.
    let mut parked = crate::backend::obj::Tab { oid: uuid::Uuid::new_v4().to_string(), name: "Old".into(), ..Default::default() };
    state.mstore.insert(&mut parked).unwrap();
    let mut old_pane = Block {
        oid: uuid::Uuid::new_v4().to_string(),
        parentoref: format!("tab:{}", parked.oid),
        meta: serde_json::from_value(json!({ "view": "agent", "agentId": def.id })).unwrap(),
        ..Default::default()
    };
    state.mstore.insert(&mut old_pane).unwrap();
    let mut old_ws = crate::backend::obj::Workspace { oid: uuid::Uuid::new_v4().to_string(), name: "Old".into(), tabids: vec![parked.oid.clone()], ..Default::default() };
    state.mstore.insert(&mut old_ws).unwrap();
    add_pane_with_meta(&state, &main.workspaceid, json!({ "view": "agent", layout_file::META_LAYOUT_AGENT: def.id, "agentName": def.name })).await;

    let notes = start_agents(&state).await;

    assert!(!notes.iter().any(|n| n.contains("already has a pane")), "{notes:?}");
}

/// One `workspace.importuserworkspace` call on a fresh connection: not the window and not an agent (`None`, `false`), an
/// agent's (`Some`), or the person's proven window (`None`, `true`).
async fn import_command(state: &AppState, agent: Option<&str>, window: bool, data: serde_json::Value) -> (String, Option<serde_json::Value>) {
    use crate::backend::rpc::engine::WshRpcEngine;
    use crate::backend::rpc_types::{RpcContext, RpcMessage, COMMAND_WORKSPACE_IMPORT_USER_WORKSPACE};
    let (engine, mut rx) = WshRpcEngine::new();
    crate::server::app_api::workspace_import::register(&engine, state);
    if let Some(agent) = agent {
        engine.set_rpc_context(RpcContext { agent_id: agent.into(), ..Default::default() });
    }
    if window {
        assert!(engine.mark_operator_proven());
    }
    engine.handle_message(RpcMessage { command: COMMAND_WORKSPACE_IMPORT_USER_WORKSPACE.into(), reqid: "r".into(), data: Some(data), ..Default::default() });
    let resp = tokio::time::timeout(std::time::Duration::from_secs(20), rx.recv()).await.unwrap().unwrap();
    (resp.error, resp.data)
}

#[tokio::test]
async fn only_the_persons_window_imports_and_the_http_service_route_no_longer_does() {
    let state = fresh_state().await;
    let main = workspace_with_a_closed_window(&state).await;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("Mine.agentmux-workspace.json");
    export(&state.mstore, &path.to_string_lossy(), &ctx()).unwrap();
    let request = |run: bool| json!({ "path": path.to_string_lossy(), "run_commands": run, "window_id": main.oid });
    let workspaces = |state: &AppState| state.mstore.user_workspace_list().unwrap().len();
    let before = workspaces(&state);

    // An agent, even one that asks for the commands to run, and a connection that is neither it nor the window: refused,
    // and nothing is imported.
    for (who, agent) in [("an agent", Some("AgentX")), ("an unproven connection", None)] {
        let (err, _) = import_command(&state, agent, false, request(true)).await;
        assert!(err.starts_with("FORBIDDEN") && err.contains("ask the person to import"), "{who}: {err}");
    }
    assert_eq!(workspaces(&state), before, "a refused call imports nothing");

    // The HTTP service route, which cannot tell who calls it, refuses with the command's name.
    let http = WebCallType {
        service: "workspace".into(),
        method: "ImportUserWorkspace".into(),
        uicontext: None,
        args: vec![json!(path.to_string_lossy()), json!(true), json!(main.oid)],
    };
    let reply = crate::server::service::run_service_call(&state, &http).await;
    let error = reply.error.unwrap_or_default();
    assert!(!reply.success && error.starts_with("FORBIDDEN") && error.contains("ask the person to import"), "{error}");
    assert_eq!(workspaces(&state), before, "a body that says run_commands changes nothing on the route");

    // The person's proven window imports, and the answer is what the window shows.
    let (err, data) = import_command(&state, None, true, request(false)).await;
    assert_eq!(err, "", "the window's own import works");
    let data = data.expect("the import answers");
    assert_eq!(data["name"], "Default Workspace 2");
    assert!(data["notes"].is_array() && data["closed"].is_array(), "{data}");
    wait_for_switch().await;
    assert_eq!(workspaces(&state), before + 1);
}
