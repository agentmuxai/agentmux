// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! One pane runs an agent at a time, for every kind of controller. The agent's CLI is a script `node` runs, which stays up and
//! adds a line to `starts` in its folder each time it is run: every kind starts it as its own CLI, whatever it then says to it.

use super::*;
use crate::backend::obj::Block;
use crate::server::tests::test_state;

/// An agent and the script that stands in for its CLI, on one kind of controller.
struct Agent {
    kind: &'static str,
    uid: String,
    dir: tempfile::TempDir,
}

impl Agent {
    /// `None` without `node`.
    fn new(kind: &'static str) -> Option<Self> {
        let has_node = std::env::var_os("PATH").is_some_and(|p| std::env::split_paths(&p).any(|d| d.join("node").is_file() || d.join("node.exe").is_file()));
        if !has_node {
            eprintln!("one_live_pane_tests: `node` not on PATH, skipping");
            return None;
        }
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("cli.js"), r#"require("fs").appendFileSync(__dirname + "/starts", process.pid + "\n"); setInterval(() => {}, 1000);"#).unwrap();
        Some(Self { kind, uid: format!("uid-{}", uuid::Uuid::new_v4()), dir })
    }

    /// A pane of the agent; `closed_for`: it was closed because the agent is open in that one.
    fn pane(&self, state: &AppState, closed_for: Option<&str>) -> String {
        let mut block = Block { oid: uuid::Uuid::new_v4().to_string(), ..Default::default() };
        block.meta = serde_json::from_value(serde_json::json!({
            "view": "agent", "controller": self.kind, "agentId": self.uid, "agentProvider": "claude", "agent:sessionid": format!("sid-{}", self.uid),
            "cmd": "node", "cmd:args": [self.dir.path().join("cli.js").to_string_lossy()], "cmd:env": {},
        }))
        .unwrap();
        if let Some(holder) = closed_for {
            block.meta.insert("agent:last_failure".to_string(), serde_json::json!({ "code": "open_in_other_pane", "holderBlockId": holder }));
        }
        state.mstore.insert(&mut block).unwrap();
        block.oid
    }
}

/// The pane is shown (a window reload, a restart): what the window asks for when it mounts one. Its process status after it.
fn show(state: &AppState, id: &str) -> String {
    controller_resync(state, &RpcContext::default(), serde_json::json!({ "blockid": id, "tabid": "t", "forcerestart": false })).unwrap();
    status(id)
}

fn status(id: &str) -> String {
    blockcontroller::get_block_controller_status(id).expect("a controller").shellprocstatus
}

fn says_open_elsewhere(state: &AppState, id: &str) -> bool {
    blockcontroller::core::closed_for_another_pane(&state.mstore.must_get::<Block>(id).unwrap().meta)
}

fn end(ids: &[&str]) {
    for id in ids {
        if let Some(ctrl) = blockcontroller::get_controller(id) {
            let _ = ctrl.stop(false, "done");
        }
        blockcontroller::delete_controller(id);
    }
}

/// A pane that was closed because its agent is open in another one is shown, while that one is there: nothing is started in it,
/// however often. With the other pane gone it is an ordinary pane again and is resumed.
async fn a_pane_closed_for_another_starts_nothing_until_that_one_is_gone(kind: &'static str) {
    let state = test_state();
    let Some(agent) = Agent::new(kind) else { return };
    let holder = agent.pane(&state, None);
    let closed = agent.pane(&state, Some(&holder));
    for _ in 0..2 {
        assert_eq!(show(&state, &closed), "done", "{kind}: a controller and no process");
        assert!(says_open_elsewhere(&state, &closed), "{kind}: it goes on saying where the agent is");
    }

    state.mstore.delete::<Block>(&holder).unwrap();
    // One process per turn: none until a message.
    let resumed = if kind == "subprocess" { "init" } else { "running" };
    blockcontroller::delete_controller(&closed);
    assert_eq!(show(&state, &closed), resumed, "{kind}: the other pane is gone");
    assert!(!says_open_elsewhere(&state, &closed), "{kind}: it does not stay stuck on where the agent was");
    end(&[&closed]);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_persistent_agents_closed_pane_starts_nothing() {
    a_pane_closed_for_another_starts_nothing_until_that_one_is_gone("persistent").await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_acp_agents_closed_pane_starts_nothing() {
    a_pane_closed_for_another_starts_nothing_until_that_one_is_gone("acp").await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_msp_agents_closed_pane_starts_nothing() {
    a_pane_closed_for_another_starts_nothing_until_that_one_is_gone("msp").await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_app_server_agents_closed_pane_starts_nothing() {
    a_pane_closed_for_another_starts_nothing_until_that_one_is_gone("app-server").await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_per_turn_agents_closed_pane_starts_nothing() {
    a_pane_closed_for_another_starts_nothing_until_that_one_is_gone("subprocess").await;
}

/// The other pane still exists but shows another agent now, or none: it does not have this pane's agent.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_pane_that_went_to_another_agent_no_longer_has_the_first_ones() {
    let state = test_state();
    for now in [serde_json::json!("uid-of-another-agent"), serde_json::Value::Null] {
        let Some(agent) = Agent::new("acp") else { return };
        let holder = agent.pane(&state, None);
        let closed = agent.pane(&state, Some(&holder));
        update_object_meta(&state.mstore, &format!("block:{holder}"), &serde_json::from_value(serde_json::json!({ "agentId": now })).unwrap()).unwrap();
        assert_eq!(show(&state, &closed), "running", "{now}");
        assert!(!says_open_elsewhere(&state, &closed), "{now}");
        end(&[&closed]);
    }
}

/// The pane that has the agent is closed while its duplicate is on screen: the duplicate's window hears at once that the agent
/// is not there any more. A pane that names another one is left alone.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn closing_the_pane_that_has_the_agent_tells_the_window_of_its_duplicate() {
    let state = test_state();
    let Some(agent) = Agent::new("acp") else { return };
    let (gone, stays) = (agent.pane(&state, None), agent.pane(&state, None));
    let (closed, other) = (agent.pane(&state, Some(&gone)), agent.pane(&state, Some(&stays)));
    let mut window = state.event_bus.register_ws("duplicate-on-screen", "t");
    blockcontroller::one_live_pane::spawn_holder_watch(state.srv_events_tx.subscribe(), state.mstore.clone(), state.event_bus.clone(), state.broker.clone());
    state.srv_events_tx.send(agentmux_common::ipc::Event::BlockDeleted { block_id: gone, tab_id: "t".into(), version: 1 }).unwrap();
    for _ in 0..200 {
        if !says_open_elsewhere(&state, &closed) {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
    assert!(!says_open_elsewhere(&state, &closed));
    assert!(says_open_elsewhere(&state, &other), "its agent is still where it says");
    let told = std::iter::from_fn(|| window.priority.try_recv().ok()).any(|f| f["eventtype"] == "waveobj:update" && f["oref"] == format!("block:{closed}"));
    assert!(told, "the open windows are told");
}
