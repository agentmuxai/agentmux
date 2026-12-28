// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! A CLI that ends while its turn runs, against a real process: the pane gets one failure that says so, and the turn is recorded
//! as exited. A stop somebody asked for, and an exit between turns, are no failure.

use super::super::*;
use crate::agents::failure::{FailureClass, CUT_OFF_TITLE};
use crate::backend::agent_state::failure_of_block;
use crate::backend::blockcontroller::health::TurnEnd;
use crate::backend::obj::Block;

/// "work" starts a turn that never ends, "leave" one that exits in the middle of it; anything else is answered.
const STUB: &str = r#"
const out = (o) => process.stdout.write(JSON.stringify(o) + "\n");
const rl = require("readline").createInterface({ input: process.stdin });
out({ type: "system", subtype: "init", session_id: "stub-session" });
rl.on("line", (line) => {
  let m;
  try { m = JSON.parse(line); } catch { return; }
  if (m.type !== "user") return;
  const text = JSON.stringify(m.message);
  out({ type: "assistant", session_id: "stub-session", message: { role: "assistant", content: [{ type: "text", text: "on it" }] } });
  if (text.includes("work")) return;
  if (text.includes("leave")) return void setTimeout(() => process.exit(3), 100);
  out({ type: "result", subtype: "success", is_error: false, result: "done", session_id: "stub-session" });
});
rl.on("close", () => process.exit(0));
"#;

struct Pane {
    c: Arc<PersistentSubprocessController>,
    broker: Arc<mps::Broker>,
    mstore: Arc<Store>,
    block_id: String,
    stub: std::path::PathBuf,
}

impl Drop for Pane {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.stub);
    }
}

async fn until(what: &str, mut done: impl FnMut() -> bool) {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(60);
    while !done() {
        assert!(std::time::Instant::now() < deadline, "timed out waiting for {what}");
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
}

impl Pane {
    /// A pane whose stub was told `text`, or `None` without node.
    fn told(text: &str) -> Option<Self> {
        let has_node = std::env::var_os("PATH")
            .is_some_and(|path| std::env::split_paths(&path).any(|dir| dir.join("node").is_file() || dir.join("node.exe").is_file()));
        if !has_node {
            eprintln!("killed_mid_turn tests: `node` not on PATH, skipping");
            return None;
        }
        let stub = std::env::temp_dir().join(format!("agentmux-killed-mid-turn-stub-{}.js", uuid::Uuid::new_v4()));
        std::fs::write(&stub, STUB).unwrap();
        let mstore = Arc::new(Store::open_in_memory().unwrap());
        let mut block = Block { oid: uuid::Uuid::new_v4().to_string(), ..Default::default() };
        mstore.insert(&mut block).unwrap();
        let broker = Arc::new(mps::Broker::new());
        let c = Arc::new(PersistentSubprocessController::new(
            "tab".to_string(),
            block.oid.clone(),
            Some(Arc::clone(&broker)),
            None,
            Some(Arc::clone(&mstore)),
            None,
        ));
        c.set_self_ref();
        let config = PersistentSpawnConfig {
            cli_command: "node".to_string(),
            cli_args: vec![stub.to_string_lossy().to_string()],
            working_dir: String::new(),
            env_vars: HashMap::new(),
            session_id_field: "session_id".to_string(),
            resume_flag: "--resume".to_string(),
            session_id: String::new(),
            message_id: None,
        };
        let line = format!(r#"{{"type":"user","message":{{"role":"user","content":[{{"type":"text","text":"{text}"}}]}}}}"#);
        c.send_message(line, config).unwrap();
        Some(Pane { c, broker, mstore, block_id: block.oid, stub })
    }

    async fn working(&self) -> u32 {
        until("the message to be with the process", || {
            let inner = self.c.inner.lock().unwrap();
            let sent = inner.current_pid.is_some() && inner.pending_send_messages.is_empty() && !inner.drain_claim && !inner.drain_send_in_flight;
            sent && self.c.health_monitor.is_active_turn()
        })
        .await;
        self.c.inner.lock().unwrap().current_pid.expect("the process is running")
    }

    async fn gone(&self) {
        until("the process to be gone", || {
            let inner = self.c.inner.lock().unwrap();
            inner.current_pid.is_none() && inner.proc_status == STATUS_DONE
        })
        .await;
        // The failure and the end of the turn follow the exit.
        until("the turn to be over", || !self.c.health_monitor.is_active_turn()).await;
        tokio::time::sleep(std::time::Duration::from_millis(200)).await;
    }

    fn failures(&self) -> Vec<String> {
        self.broker
            .read_event_history(mps::EVENT_AGENT_FAILURE, &format!("block:{}", self.block_id), 10)
            .iter()
            .map(|e| e.data.as_ref().unwrap()["code"].as_str().unwrap().to_string())
            .collect()
    }

    fn stored(&self) -> Option<FailureClass> {
        self.mstore.get::<Block>(&self.block_id).ok().flatten().and_then(|b| failure_of_block(&b)).map(|f| f.code)
    }

    /// The title of the last failure the pane was told of.
    fn said(&self) -> String {
        let events = self.broker.read_event_history(mps::EVENT_AGENT_FAILURE, &format!("block:{}", self.block_id), 1);
        events[0].data.as_ref().unwrap()["title"].as_str().unwrap().to_string()
    }

    /// The last status the pane was told: (what the process does, whether a turn runs).
    fn status(&self) -> (String, bool) {
        let events = self.broker.read_event_history(mps::EVENT_CONTROLLER_STATUS, &format!("block:{}", self.block_id), 1);
        let last = events.last().expect("a status was published").data.clone().unwrap();
        let last: BlockControllerRuntimeStatus = serde_json::from_value(last).unwrap();
        (last.shellprocstatus, last.turn_active)
    }

    /// The state the server gives the pane's agent.
    fn state(&self) -> Option<crate::backend::agent_state::AgentState> {
        crate::backend::blockcontroller::register_controller(&self.block_id, self.c.clone());
        let state = crate::backend::agent_state::current_state(&self.mstore, &self.block_id);
        crate::backend::blockcontroller::delete_controller(&self.block_id);
        state
    }

    fn end(&self) -> Option<TurnEnd> {
        self.c.health_monitor.last_end()
    }
}

/// A kill leaves a signal on Unix. On Windows it leaves only an exit code, which the process could have chosen itself.
const KILLED: (&str, FailureClass, &str) = if cfg!(unix) {
    ("killed", FailureClass::Killed, "Agent process was killed")
} else {
    ("unknown_non_zero", FailureClass::UnknownNonZero, CUT_OFF_TITLE)
};

#[tokio::test(flavor = "multi_thread")]
async fn a_cli_killed_in_a_turn_is_one_failure_that_says_so() {
    let Some(pane) = Pane::told("work") else { return };
    let events: Arc<Mutex<Vec<String>>> = Arc::default();
    let heard = Arc::clone(&events);
    pane.broker.add_observer(Arc::new(move |e: &mps::MuxEvent| {
        if e.event == mps::EVENT_AGENT_FAILURE {
            heard.lock().unwrap().push(e.data.as_ref().unwrap()["code"].to_string());
        }
    }));
    agentmux_common::process::force_kill_tree(pane.working().await).unwrap();
    pane.gone().await;
    let (code, class, title) = KILLED;
    assert_eq!(*events.lock().unwrap(), [format!("\"{code}\"")], "one failure, published once");
    assert_eq!(pane.failures(), [code]);
    assert_eq!(pane.said(), title);
    assert_eq!(pane.stored(), Some(class), "the pane still says so after a reload");
    assert_eq!(pane.end(), Some(TurnEnd::Exited));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_cli_that_exits_in_a_turn_is_one_failure() {
    let Some(pane) = Pane::told("leave") else { return };
    pane.gone().await;
    assert_eq!(pane.failures(), ["unknown_non_zero"]);
    assert_eq!(pane.said(), CUT_OFF_TITLE);
    assert_eq!(pane.end(), Some(TurnEnd::Exited));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_stop_in_a_turn_is_no_failure() {
    let Some(pane) = Pane::told("work") else { return };
    pane.working().await;
    Controller::stop(pane.c.as_ref(), true, STATUS_DONE).unwrap();
    pane.gone().await;
    assert!(pane.failures().is_empty(), "{:?}", pane.failures());
    assert_eq!(pane.stored(), None);
}

/// A Stop from outside the pane (Swarm, `agent.stop`): the pane and the Swarm hear of the end only from this report.
#[tokio::test(flavor = "multi_thread")]
async fn a_stop_says_the_turn_is_over() {
    let Some(pane) = Pane::told("work") else { return };
    pane.working().await;
    Controller::stop(pane.c.as_ref(), true, STATUS_DONE).unwrap();
    pane.gone().await;
    let last = pane.broker.read_event_history(mps::EVENT_CONTROLLER_STATUS, &format!("block:{}", pane.block_id), 1);
    let status: crate::backend::blockcontroller::BlockControllerRuntimeStatus = serde_json::from_value(last[0].data.clone().unwrap()).unwrap();
    assert_eq!((status.shellprocstatus.as_str(), status.turn_active), (STATUS_DONE, false));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_cli_killed_between_turns_is_no_failure() {
    let Some(pane) = Pane::told("hello") else { return };
    until("the turn to end", || pane.end() == Some(TurnEnd::Completed)).await;
    let pid = pane.c.inner.lock().unwrap().current_pid.expect("the process stays up");
    agentmux_common::process::force_kill_tree(pid).unwrap();
    pane.gone().await;
    assert!(pane.failures().is_empty(), "{:?}", pane.failures());
    assert_eq!(pane.end(), Some(TurnEnd::Completed), "the finished turn stays finished");
}

/// The turn is over but a subagent still runs in the background when the agent is stopped: no turn's heartbeat is left to say so.
#[tokio::test(flavor = "multi_thread")]
async fn a_stop_between_turns_tells_the_pane_nothing_runs() {
    let Some(pane) = Pane::told("hello") else { return };
    until("the turn to end", || pane.end() == Some(TurnEnd::Completed)).await;
    assert_eq!(pane.status().0, STATUS_RUNNING);
    Controller::stop(pane.c.as_ref(), true, STATUS_DONE).unwrap();
    pane.gone().await;
    // At once: the ended turn's heartbeat may still wake once, up to 20 seconds later, and would say it too.
    assert_eq!(pane.status(), (STATUS_DONE.to_string(), false));
}

/// A Stop that was asked for leaves the agent stopped; a process killed from outside leaves it in error.
#[tokio::test(flavor = "multi_thread")]
async fn a_stopped_agent_is_stopped_and_a_killed_one_is_in_error() {
    use crate::backend::agent_state::AgentState;
    let Some(stopped) = Pane::told("work") else { return };
    stopped.working().await;
    Controller::stop(stopped.c.as_ref(), true, STATUS_DONE).unwrap();
    stopped.gone().await;
    assert_eq!(stopped.state(), Some(AgentState::Stopped), "stopped on request");

    let Some(killed) = Pane::told("work") else { return };
    agentmux_common::process::force_kill_tree(killed.working().await).unwrap();
    killed.gone().await;
    assert_eq!(killed.state(), Some(AgentState::Error), "killed from outside");
}
