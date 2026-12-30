// Direct calls to the named handlers `register_handlers` wires: no engine, no RPC framing.

use super::*;
use crate::backend::obj::Block;
use crate::server::tests::test_state;

fn req<T: serde::de::DeserializeOwned>(v: serde_json::Value) -> T {
    serde_json::from_value(v).unwrap()
}

fn insert_block(state: &AppState) -> String {
    let mut block = Block { oid: uuid::Uuid::new_v4().to_string(), ..Default::default() };
    state.mstore.insert(&mut block).unwrap();
    block.oid
}

#[tokio::test]
async fn full_config_is_a_json_object() {
    let state = test_state();
    assert!(get_full_config(&state).unwrap().is_object());
}

#[tokio::test]
async fn set_meta_then_get_meta_round_trips_a_key() {
    let state = test_state();
    let id = insert_block(&state);
    set_meta(&state, &RpcContext::default(), serde_json::json!({ "oref": format!("block:{id}"), "meta": { "ws-test:key": "v1" } })).unwrap();
    let meta = get_meta(&state, serde_json::json!({ "oref": format!("block:{id}") })).unwrap();
    assert_eq!(meta["ws-test:key"], "v1");
}

#[tokio::test]
async fn get_meta_of_a_missing_object_is_an_error() {
    let state = test_state();
    let err = get_meta(&state, serde_json::json!({ "oref": format!("block:{}", uuid::Uuid::new_v4()) })).unwrap_err();
    assert!(err.starts_with("getmeta: object "), "{err}");
}

#[tokio::test]
async fn a_sub_block_is_linked_to_its_parent_and_unlinked_on_delete() {
    let state = test_state();
    let parent = insert_block(&state);
    let oref = create_sub_block(&state, &RpcContext::default(), serde_json::json!({ "parentblockid": parent, "blockdef": { "meta": {} } })).unwrap();
    let child = oref.strip_prefix("block:").expect("a block: oref").to_string();
    let linked = state.mstore.must_get::<Block>(&parent).unwrap().subblockids.unwrap_or_default();
    assert_eq!(linked, vec![child.clone()]);
    assert_eq!(state.mstore.must_get::<Block>(&child).unwrap().parentoref, format!("block:{parent}"));

    delete_sub_block(&state, &RpcContext::default(), req(serde_json::json!({ "blockid": child }))).unwrap();
    assert!(state.mstore.get::<Block>(&child).unwrap().is_none());
    assert!(state.mstore.must_get::<Block>(&parent).unwrap().subblockids.unwrap_or_default().is_empty());
}

#[tokio::test]
async fn controller_resync_of_an_unknown_block_is_an_error() {
    let state = test_state();
    let err = controller_resync(&state, &RpcContext::default(), serde_json::json!({ "blockid": "no-such-block", "tabid": "t" })).unwrap_err();
    assert_eq!(err, "controllerresync: block no-such-block not found");
}

/// An agent's pane as it is after a restart: a session to resume, and a CLI (a script `node` runs) that stays up
/// and adds a line to `starts` in the folder each time it is run. `None` without `node`.
fn agent_pane(state: &AppState, desired: serde_json::Value) -> Option<(String, tempfile::TempDir)> {
    let has_node = std::env::var_os("PATH").is_some_and(|p| std::env::split_paths(&p).any(|d| d.join("node").is_file() || d.join("node.exe").is_file()));
    if !has_node {
        eprintln!("ws_register_tests: `node` not on PATH, skipping");
        return None;
    }
    let dir = tempfile::tempdir().unwrap();
    let stub = dir.path().join("cli.js");
    // A session of its own: one that is open in another pane is not resumed, and tests run side by side.
    let session = format!("sid-{}", uuid::Uuid::new_v4());
    let script = r#"require("fs").appendFileSync(__dirname + "/starts", process.pid + "\n"); process.stdout.write(JSON.stringify({ type: "system", subtype: "init", session_id: "SESSION" }) + "\n"); setInterval(() => {}, 1000);"#;
    std::fs::write(&stub, script.replace("SESSION", &session)).unwrap();
    let mut block = Block { oid: uuid::Uuid::new_v4().to_string(), ..Default::default() };
    let meta = serde_json::json!({
        "view": "agent", "controller": "persistent", "agentProvider": "claude", "agent:sessionid": session,
        "cmd": "node", "cmd:args": [stub.to_string_lossy()], "cmd:env": {}, "agent:desired": desired,
    });
    block.meta = serde_json::from_value(meta).unwrap();
    state.mstore.insert(&mut block).unwrap();
    Some((block.oid, dir))
}

/// The pane is shown (a window reload, a restart, an upgrade): what the window asks for when it mounts one.
fn show_pane(state: &AppState, id: &str) -> String {
    controller_resync(state, &RpcContext::default(), serde_json::json!({ "blockid": id, "tabid": "t", "forcerestart": false })).unwrap();
    blockcontroller::get_block_controller_status(id).expect("a controller").shellprocstatus
}

fn desired(state: &AppState, id: &str) -> Option<String> {
    crate::server::app_api::agent_attach::desired_of(&state.mstore.must_get::<Block>(id).unwrap())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn showing_the_pane_of_a_stopped_agent_does_not_run_it_and_leaves_its_record() {
    let state = test_state();
    let Some((id, _dir)) = agent_pane(&state, serde_json::json!("stopped")) else { return };
    for _ in 0..2 {
        assert_eq!(show_pane(&state, &id), "done", "a controller and no process");
        assert_eq!(desired(&state, &id).as_deref(), Some("stopped"), "its record is unchanged");
    }
    blockcontroller::delete_controller(&id);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn showing_the_pane_of_an_agent_that_was_running_resumes_it() {
    let state = test_state();
    for wanted in [serde_json::json!("running"), serde_json::Value::Null] {
        let Some((id, _dir)) = agent_pane(&state, wanted.clone()) else { return };
        assert_eq!(show_pane(&state, &id), "running", "{wanted}");
        assert_eq!(desired(&state, &id).as_deref(), wanted.as_str(), "{wanted}: its record is unchanged");
        blockcontroller::get_controller(&id).unwrap().stop(false, "done").unwrap();
        blockcontroller::delete_controller(&id);
    }
}

/// `id`'s agent is stopped by AgentMux itself for `why`, then its pane is shown. The process status after it, and what the
/// open windows were told the agent should be doing, if anything.
async fn stop_by_agentmux_then_show(state: &AppState, id: &str, why: &str) -> (String, Option<String>) {
    crate::server::app_api::agent_attach::set_stopped_by_agentmux(state, id, why);
    let mut window = state.event_bus.register_ws(&format!("window-{id}"), "t");
    // The stop is older than the showing, by more than the clock's own step.
    tokio::time::sleep(std::time::Duration::from_millis(5)).await;
    let status = show_pane(state, id);
    let mut told = None;
    while let Ok(frame) = window.priority.try_recv() {
        if frame["eventtype"] == "waveobj:update" && frame["oref"] == format!("block:{id}") {
            told = frame["data"]["obj"]["meta"]["agent:desired"].as_str().map(str::to_string);
        }
    }
    (status, told)
}

fn change_meta(state: &AppState, id: &str, change: serde_json::Value) {
    update_object_meta(&state.mstore, &format!("block:{id}"), &serde_json::from_value(change).unwrap()).unwrap();
}

/// What a pane closed because its agent is open in another one carries.
fn closed_for_another_pane(state: &AppState) -> serde_json::Value {
    serde_json::json!({ "agent:last_failure": { "code": "open_in_other_pane", "holderBlockId": insert_block(state) } })
}

/// AgentMux stopped the agent by itself (idle with no view) and its pane is shown again, as when a closed window is reopened:
/// that runs it in its session, and its record kept saying stopped, so the pane said "Stopped" beside a live process.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn showing_the_pane_of_an_agent_agentmux_stopped_runs_it_and_records_it_as_running() {
    let state = test_state();
    let Some((id, _dir)) = agent_pane(&state, serde_json::Value::Null) else { return };

    let (status, told) = stop_by_agentmux_then_show(&state, &id, "idle with no view").await;
    assert_eq!(status, "running");
    assert_eq!(desired(&state, &id).as_deref(), Some("running"));
    let meta = state.mstore.must_get::<Block>(&id).unwrap().meta;
    assert!(meta.get("agent:stopped_by_agentmux").is_none_or(serde_json::Value::is_null), "{meta:?}");
    assert_eq!(told.as_deref(), Some("running"), "the open windows are told");

    blockcontroller::get_controller(&id).unwrap().stop(false, "done").unwrap();
    blockcontroller::delete_controller(&id);
}

/// Showing the pane does not always start the agent: a resume that can't run waits for the next message and is no error.
/// Recorded as running then, the pane would lose "Stopped" and its Start with no process behind it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn showing_the_pane_of_an_agent_agentmux_stopped_that_does_not_start_leaves_it_stopped() {
    let state = test_state();
    for (case, change, shown) in [
        ("no session to resume", serde_json::json!({ "agent:sessionid": null }), "init"),
        ("nothing says how to run it", serde_json::json!({ "cmd:args": null }), "init"),
        ("closed for another pane", closed_for_another_pane(&state), "done"),
    ] {
        let Some((id, _dir)) = agent_pane(&state, serde_json::Value::Null) else { return };
        change_meta(&state, &id, change);
        let (status, told) = stop_by_agentmux_then_show(&state, &id, "idle with no view").await;
        assert_eq!(status, shown, "{case}: a controller and no process");
        assert_eq!(desired(&state, &id).as_deref(), Some("stopped"), "{case}");
        assert_eq!(told, None, "{case}: the open windows are not told");
        blockcontroller::delete_controller(&id);
    }
}

/// An agent that runs one process per turn (a container agent) has none between turns and is idle then, so that is what its
/// shown pane says after AgentMux's own stop. Not a pane that was closed because the agent is open in another one.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn showing_the_pane_of_a_per_turn_agent_agentmux_stopped_records_it_as_running_unless_it_is_open_elsewhere() {
    let state = test_state();
    let per_turn = serde_json::json!({ "controller": "subprocess", "agentMode": "container" });
    for (why, change, wanted) in [
        ("idle with no view", serde_json::json!({}), "running"),
        ("duplicate pane", closed_for_another_pane(&state), "stopped"),
    ] {
        let Some((id, _dir)) = agent_pane(&state, serde_json::Value::Null) else { return };
        change_meta(&state, &id, per_turn.clone());
        change_meta(&state, &id, change);
        let (status, told) = stop_by_agentmux_then_show(&state, &id, why).await;
        assert_eq!(status, if wanted == "running" { "init" } else { "done" }, "{why}: no process until a message");
        assert_eq!(desired(&state, &id).as_deref(), Some(wanted), "{why}");
        assert_eq!(told.as_deref(), (wanted == "running").then_some("running"), "{why}: what the open windows are told");
        blockcontroller::delete_controller(&id);
    }
}

/// A window that opens an agent's pane and a start of the agent asked for its process at the same moment, and it was run twice:
/// the second ended what the first had just started.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_window_and_a_start_at_the_same_moment_leave_one_process() {
    let state = test_state();
    for round in 0..3 {
        let Some((id, dir)) = agent_pane(&state, serde_json::json!("running")) else { return };
        let together = std::sync::Arc::new(tokio::sync::Barrier::new(2));
        let ask = |start: bool| {
            let (state, id, together) = (state.clone(), id.clone(), together.clone());
            tokio::spawn(async move {
                together.wait().await;
                if start {
                    let block = state.mstore.must_get::<Block>(&id).unwrap();
                    crate::server::app_api::agent_attach::resync_for_start(&state, &block, "t").unwrap();
                } else {
                    show_pane(&state, &id);
                }
                blockcontroller::get_controller(&id).expect("a controller")
            })
        };
        let (window, start) = (ask(false), ask(true));
        let (window, start) = (window.await.unwrap(), start.await.unwrap());

        let now = blockcontroller::get_controller(&id).expect("a controller");
        assert!(std::sync::Arc::ptr_eq(&window, &now) && std::sync::Arc::ptr_eq(&start, &now), "round {round}: the second replaced the first");
        assert_eq!(blockcontroller::get_block_controller_status(&id).unwrap().shellprocstatus, "running", "round {round}");
        let starts = || std::fs::read_to_string(dir.path().join("starts")).unwrap_or_default().lines().count();
        for _ in 0..400 {
            if starts() > 0 {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        }
        // Time for a second one, had there been one, to say so too.
        tokio::time::sleep(std::time::Duration::from_millis(200)).await;
        assert_eq!(starts(), 1, "round {round}: one process was run");

        now.stop(false, "done").unwrap();
        blockcontroller::delete_controller(&id);
    }
}

fn decision(outcome: &str, scope: &str) -> CommandToolDecisionData {
    req(serde_json::json!({ "blockid": "no-such-block", "request_id": "tu-1", "outcome": outcome, "scope": scope }))
}

#[test]
fn tool_decision_refuses_an_unknown_outcome_or_scope_and_a_block_with_no_controller() {
    assert!(tool_decision(decision("maybe", "once")).unwrap_err().contains("invalid outcome 'maybe'"));
    assert!(tool_decision(decision("allow", "forever")).unwrap_err().contains("invalid scope 'forever'"));
    assert_eq!(tool_decision(decision("allow", "once")).unwrap_err(), "tooldecision: no controller for block no-such-block");
}

#[test]
fn agent_answer_and_cancel_keep_the_errors_the_frontend_matches() {
    let answer = agent_answer(serde_json::json!({ "blockid": "b", "tool_use_id": "", "answers": {} })).unwrap_err();
    assert_eq!(answer, "agent.answer: MISSING_ARG: tool_use_id");
    let cancel = agent_cancel(req(serde_json::json!({ "blockid": "no-such-block", "tool_use_id": "tu-1" }))).unwrap_err();
    assert_eq!(cancel, "agent.cancel: no controller for block no-such-block");
}

fn dock(node: &str, block: &str, background: bool) -> CommandDockNodeStatusData {
    req(serde_json::json!({ "blockid": block, "node_id": node, "tool_name": "Bash", "status": "success", "run_in_background": background }))
}

#[tokio::test]
async fn a_background_launch_is_listed_with_its_pid_and_then_completed() {
    let state = test_state();
    let block = insert_block(&state);
    dock_node_status(&state, dock("node-1", &block, true)).unwrap();
    background_task_pid(&state, req(serde_json::json!({ "blockid": block, "node_id": "node-1", "pid": 4242 }))).unwrap();

    let list = |state: &AppState| list_background_tasks(state, req(serde_json::json!({ "blockid": block }))).unwrap();
    let tasks = list(&state);
    assert_eq!(tasks.len(), 1);
    assert_eq!((tasks[0].id.as_str(), tasks[0].pid, tasks[0].status), ("node-1", Some(4242), "running"));

    background_task_completion(&state, req(serde_json::json!({ "blockid": block, "node_id": "node-1", "status": "done" }))).unwrap();
    assert_eq!(list(&state)[0].status, "done");
}

#[tokio::test]
async fn a_status_push_that_is_not_a_background_launch_records_no_task() {
    let state = test_state();
    let block = insert_block(&state);
    dock_node_status(&state, dock("node-2", &block, false)).unwrap();
    assert!(list_background_tasks(&state, req(serde_json::json!({ "blockid": block }))).unwrap().is_empty());
}

// Answering a question or a permission an agent put to the person is the person's: only the AgentMux window,
// proven through the host, may. Each of the three calls is checked through an engine, since the guard is in
// the registration, ahead of the handler the tests above call directly.
async fn answer_call(ctx: RpcContext, command: &str, data: serde_json::Value) -> Result<(), String> {
    let (engine, mut rx) = WshRpcEngine::new();
    let state = test_state();
    register_tool_decision_and_narration(&engine, &state);
    register_agent_questions(&engine, &state);
    engine.set_rpc_context(ctx);
    engine.handle_message(crate::backend::rpc_types::RpcMessage {
        command: command.to_string(),
        reqid: "req-answer".to_string(),
        data: Some(data),
        ..Default::default()
    });
    let resp = tokio::time::timeout(std::time::Duration::from_secs(10), rx.recv()).await.unwrap().unwrap();
    if resp.error.is_empty() { Ok(()) } else { Err(resp.error) }
}

/// Each call with arguments that get past the guard to the handler's own first error.
fn answer_calls() -> Vec<(&'static str, serde_json::Value, &'static str)> {
    vec![
        (COMMAND_TOOL_DECISION, serde_json::json!({ "blockid": "no-such-block", "request_id": "tu-1", "outcome": "allow", "scope": "once" }), "tooldecision: no controller for block no-such-block"),
        (COMMAND_AGENT_ANSWER, serde_json::json!({ "blockid": "b", "tool_use_id": "", "answers": {} }), "agent.answer: MISSING_ARG: tool_use_id"),
        (COMMAND_AGENT_CANCEL, serde_json::json!({ "blockid": "no-such-block", "tool_use_id": "tu-1" }), "agent.cancel: no controller for block no-such-block"),
    ]
}

#[tokio::test]
async fn the_answer_calls_pass_the_window_to_the_handler() {
    for (command, data, reaches) in answer_calls() {
        let err = answer_call(RpcContext::operator_for_tests(), command, data).await.unwrap_err();
        assert_eq!(err, reaches, "{command}: the window gets as far as the handler");
    }
}

#[tokio::test]
async fn the_answer_calls_refuse_a_connection_registered_as_an_agent_even_with_the_proof() {
    for (command, data, _) in answer_calls() {
        let agent = RpcContext { agent_id: "AgentX".into(), operator_proven: true, ..Default::default() };
        let err = answer_call(agent, command, data).await.unwrap_err();
        assert!(err.starts_with("FORBIDDEN: only the person answers"), "{command}: {err}");
    }
}

#[tokio::test]
async fn the_answer_calls_refuse_a_connection_that_is_not_the_window() {
    for (command, data, _) in answer_calls() {
        let err = answer_call(RpcContext::default(), command, data).await.unwrap_err();
        assert!(err.contains("isn't the AgentMux window"), "{command}: {err}");
    }
}

/// The pane's own block also holds what the agent's process saves (its session, its process id). A shell opened or closed in
/// the pane changes its link in that block, and must not put back what the block held a moment before.
#[tokio::test(flavor = "multi_thread")]
async fn opening_and_closing_a_shell_in_a_pane_keeps_what_was_saved_on_the_pane_meanwhile() {
    let state = test_state();
    let parent = insert_block(&state);
    let oref = format!("block:{parent}");
    let done = std::sync::atomic::AtomicBool::new(false);
    std::thread::scope(|scope| {
        scope.spawn(|| {
            while !done.load(std::sync::atomic::Ordering::Relaxed) {
                let shell = create_sub_block(&state, &RpcContext::default(), serde_json::json!({ "parentblockid": parent, "blockdef": { "meta": {} } })).unwrap();
                let close = serde_json::json!({ "blockid": shell.trim_start_matches("block:") });
                delete_sub_block(&state, &RpcContext::default(), serde_json::from_value(close).unwrap()).unwrap();
            }
        });
        // One writer of this key, so what it saved last is what must be there.
        let undone = (0..1000).find(|n| {
            let save = std::iter::once(("ws-test:session".to_string(), serde_json::json!(n))).collect();
            crate::backend::wcore::object_meta::update_object_meta(&state.mstore, &oref, &save).unwrap();
            std::thread::yield_now();
            state.mstore.must_get::<Block>(&parent).unwrap().meta["ws-test:session"] != serde_json::json!(n)
        });
        done.store(true, std::sync::atomic::Ordering::Relaxed);
        assert_eq!(undone, None, "the save that a shell undid");
    });
    let links = state.mstore.must_get::<Block>(&parent).unwrap().subblockids;
    assert_eq!(links, Some(vec![]), "every shell that was opened is closed");
}
