// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! One pane runs an agent at a time, for every kind of controller. The agent's CLI is a script `node` runs, which stays up and
//! adds a line to `starts` in its folder each time it is run: every kind starts it as its own CLI, whatever it then says to it.
//! It ends with an error once its folder has a file `crash`, and writes one named `overlap` when it is run while an earlier run
//! of it has not ended.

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
        std::fs::write(dir.path().join("cli.js"), r#"const fs = require("fs"); const starts = __dirname + "/starts";
for (const pid of fs.existsSync(starts) ? fs.readFileSync(starts, "utf8").trim().split("\n") : []) try { process.kill(Number(pid), 0); fs.writeFileSync(__dirname + "/overlap", pid); } catch {}
fs.appendFileSync(starts, process.pid + "\n"); setInterval(() => { if (fs.existsSync(__dirname + "/crash")) process.exit(1); }, 25);"#).unwrap();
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

impl Drop for Agent {
    /// Its processes end with it. A stop only asks a task to end one, and the test can be over before that task has run: then
    /// the process stays, and on Windows the test waits without end for the output it still reads from it.
    fn drop(&mut self) {
        let what = sysinfo::ProcessRefreshKind::nothing().with_cmd(sysinfo::UpdateKind::Always).without_tasks();
        let mut now = sysinfo::System::new();
        now.refresh_processes_specifics(sysinfo::ProcessesToUpdate::All, true, what);
        let ours = |p: &&sysinfo::Process| p.cmd().iter().any(|arg| std::path::Path::new(arg).starts_with(self.dir.path()));
        now.processes().values().filter(ours).for_each(|p| {
            p.kill();
        });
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

/// The kinds that keep one process and hold no lease on their agent.
const NO_LEASE: [&str; 3] = ["acp", "msp", "app-server"];

impl Agent {
    /// How often its CLI was run, once at least `least` runs have said so.
    async fn starts(&self, least: usize) -> usize {
        let read = || std::fs::read_to_string(self.dir.path().join("starts")).unwrap_or_default().lines().count();
        for _ in 0..400 {
            if read() >= least {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(25)).await;
        }
        // Time for one more, had there been one, to say so too.
        tokio::time::sleep(std::time::Duration::from_millis(200)).await;
        read()
    }
}

/// A message typed in pane `id`, the whole way a message goes.
async fn message(state: &AppState, id: &str) -> Result<(), String> {
    use crate::server::agent_handlers::{run_agent_turn, AgentTurnDeps, TurnRegistration};
    let from = crate::backend::message_origin::MessageOrigin::user();
    run_agent_turn(&AgentTurnDeps::from_state(state), id.to_string(), "hello".to_string(), None, TurnRegistration::Skip, from, Vec::new()).await
}

async fn until_status(id: &str, wanted: &str) {
    for _ in 0..400 {
        if status(id) == wanted {
            return;
        }
        tokio::time::sleep(std::time::Duration::from_millis(25)).await;
    }
    panic!("{id} is {} and not {wanted}", status(id));
}

fn in_a_turn(id: &str, active: bool) {
    blockcontroller::get_controller(id).unwrap().turn_tracker().unwrap().set_active_turn(active);
}

/// The agent runs in one pane and a second one asks for it: shown, opened (a forced restart) or with a message. It is not run
/// twice; the second pane says where the agent is, which is what Open here and Move here act on.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_agent_that_runs_in_one_pane_is_not_started_in_a_second() {
    let state = test_state();
    for kind in NO_LEASE {
        let Some(agent) = Agent::new(kind) else { return };
        let (first, second) = (agent.pane(&state, None), agent.pane(&state, None));
        assert_eq!(show(&state, &first), "running", "{kind}");
        assert_eq!(show(&state, &second), "done", "{kind}: shown");
        assert_eq!(blockcontroller::one_live_pane::named_holder(&state.mstore.must_get::<Block>(&second).unwrap().meta).as_deref(), Some(first.as_str()), "{kind}");
        controller_resync(&state, &RpcContext::default(), serde_json::json!({ "blockid": second, "tabid": "t", "forcerestart": true })).unwrap();
        assert_eq!(status(&second), "done", "{kind}: opened");
        let refused = message(&state, &second).await.unwrap_err();
        assert!(refused.contains("already open in another pane"), "{kind}: {refused}");
        assert_eq!(agent.starts(1).await, 1, "{kind}");
        // The pane that has it is shown again, in another tab or window: it is the same pane, and its process goes on.
        assert_eq!(show(&state, &first), "running", "{kind}");
        assert_eq!(agent.starts(1).await, 1, "{kind}: the same process");
        end(&[&first, &second]);
    }
}

/// A pane was stopped, and the agent runs in another one since. Start and a message in the stopped pane start nothing: it says
/// where the agent is, as any second pane does.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn start_in_a_stopped_pane_says_that_the_agent_runs_in_another_one() {
    use crate::server::app_api::agent_attach;
    let state = test_state();
    for kind in NO_LEASE {
        let Some(agent) = Agent::new(kind) else { return };
        let (runs, by_start, by_message) = (agent.pane(&state, None), agent.pane(&state, None), agent.pane(&state, None));
        // The agent ran in the pane that will send, and was stopped there.
        assert_eq!(show(&state, &by_message), "running", "{kind}");
        assert_eq!(agent.starts(1).await, 1, "{kind}");
        blockcontroller::get_controller(&by_message).unwrap().stop(false, "done").unwrap();
        until_status(&by_message, "done").await;
        blockcontroller::one_live_pane::until_ended_elsewhere(&state.mstore, &runs, &state.mstore.must_get::<Block>(&runs).unwrap().meta).await;
        assert_eq!(show(&state, &runs), "running", "{kind}");
        for stopped in [&by_start, &by_message] {
            agent_attach::set_desired(&state, stopped, "stopped");
            assert!(!says_open_elsewhere(&state, stopped), "{kind}");
        }
        let started = agent_attach::start_agent_from(&state, &agent.uid, Some(&by_start)).await;
        let told = state.broker.read_event_history(<crate::backend::mps_events::AgentFailed as crate::backend::mps_events::Event>::NAME, &format!("block:{by_start}"), 1);
        assert_eq!(told.len(), 1, "{kind}: the window hears it");
        assert_eq!(started.as_deref(), Ok(runs.as_str()), "{kind}");
        let refused = message(&state, &by_message).await.unwrap_err();
        assert!(refused.contains("already open in another pane"), "{kind}: {refused}");
        for stopped in [&by_start, &by_message] {
            let meta = state.mstore.must_get::<Block>(stopped).unwrap().meta;
            assert_eq!(blockcontroller::one_live_pane::named_holder(&meta).as_deref(), Some(runs.as_str()), "{kind}");
        }
        assert_eq!((status(&runs), agent.starts(2).await), ("running".to_string(), 2), "{kind}: the same process");
        end(&[&runs, &by_start, &by_message]);
    }
}

/// Two windows, or two clicks, ask for the agent in two panes at the same moment.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn two_panes_that_start_an_agent_at_the_same_moment_run_it_once() {
    let state = test_state();
    for kind in NO_LEASE {
        for round in 0..5 {
            let Some(agent) = Agent::new(kind) else { return };
            let panes = [agent.pane(&state, None), agent.pane(&state, None)];
            let together = std::sync::Arc::new(tokio::sync::Barrier::new(2));
            let asked = panes.clone().map(|id| {
                let (state, together) = (state.clone(), together.clone());
                tokio::spawn(async move {
                    together.wait().await;
                    show(&state, &id)
                })
            });
            for task in asked {
                task.await.unwrap();
            }
            let running = panes.iter().filter(|id| status(id) == "running").count();
            assert_eq!((running, agent.starts(1).await), (1, 1), "{kind} round {round}");
            end(&[&panes[0], &panes[1]]);
        }
    }
}

/// A window shows the pane and a message comes in at the same moment, and both find the agent not running: it is started once,
/// neither is refused, and the pane never says that its agent is open in itself.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_window_and_a_message_that_start_one_pane_at_the_same_moment_start_it_once() {
    let state = test_state();
    for kind in NO_LEASE {
        for round in 0..8 {
            let Some(agent) = Agent::new(kind) else { return };
            let holder = agent.pane(&state, None);
            let pane = agent.pane(&state, Some(&holder));
            assert_eq!(show(&state, &pane), "done", "{kind}: a controller and no process");
            state.mstore.delete::<Block>(&holder).unwrap();
            let together = std::sync::Arc::new(tokio::sync::Barrier::new(2));
            let window = tokio::spawn({
                let (state, pane, together) = (state.clone(), pane.clone(), together.clone());
                async move {
                    together.wait().await;
                    show(&state, &pane)
                }
            });
            together.wait().await;
            message(&state, &pane).await.unwrap_or_else(|e| panic!("{kind} round {round}: {e}"));
            window.await.unwrap();
            assert!(!says_open_elsewhere(&state, &pane), "{kind} round {round}");
            assert_eq!((status(&pane).as_str(), agent.starts(1).await), ("running", 1), "{kind} round {round}");
            end(&[&pane]);
        }
    }
}

/// What the other pane had ends with its process, however it ended: the closed pane then starts the agent with a message, and
/// nobody has to press Move here.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn once_the_other_panes_process_is_gone_a_message_starts_the_agent_here() {
    let state = test_state();
    for kind in NO_LEASE {
        for ended in ["it crashed", "AgentMux stopped it while idle", "AgentMux was killed and started again", "its pane was closed"] {
            let Some(agent) = Agent::new(kind) else { return };
            let holder = agent.pane(&state, None);
            assert_eq!(show(&state, &holder), "running", "{kind}");
            let closed = agent.pane(&state, Some(&holder));
            assert_eq!(show(&state, &closed), "done", "{kind}");
            assert_eq!(agent.starts(1).await, 1, "{kind}");
            match ended {
                "it crashed" => {
                    let crash = agent.dir.path().join("crash");
                    std::fs::write(&crash, "").unwrap();
                    until_status(&holder, "done").await;
                    std::fs::remove_file(crash).unwrap();
                }
                "AgentMux stopped it while idle" => {
                    crate::sagas::agent_teardown::stop_by_agentmux(&state, &holder, "idle with no view").await.unwrap();
                }
                // What is left of the last run is what the store has: no controller and no process.
                "AgentMux was killed and started again" => {
                    end(&[&holder, &closed]);
                    assert_eq!(show(&state, &closed), "done", "{kind}: shown before the pane that has the agent");
                }
                _ => {
                    end(&[&holder]);
                    state.mstore.delete::<Block>(&holder).unwrap();
                }
            }
            message(&state, &closed).await.unwrap_or_else(|e| panic!("{kind}, {ended}: {e}"));
            assert_eq!(status(&closed), "running", "{kind}, {ended}");
            assert!(!says_open_elsewhere(&state, &closed), "{kind}, {ended}: it runs here, before its turn is over");
            assert_eq!(agent.starts(2).await, 2, "{kind}, {ended}: started once more");
            end(&[&closed, &holder]);
        }
    }
}

/// The pane is opened (a forced restart) while the agent runs nowhere: it runs here, and the pane says nothing else.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_pane_opened_while_nothing_runs_its_agent_has_it() {
    let state = test_state();
    for kind in NO_LEASE {
        let Some(agent) = Agent::new(kind) else { return };
        let holder = agent.pane(&state, None);
        let closed = agent.pane(&state, Some(&holder));
        controller_resync(&state, &RpcContext::default(), serde_json::json!({ "blockid": closed, "tabid": "t", "forcerestart": true })).unwrap();
        assert_eq!(status(&closed), "running", "{kind}");
        assert!(!says_open_elsewhere(&state, &closed), "{kind}");
        end(&[&closed]);
    }
}

/// The other pane was closed and its agent kept, with no pane (parked). Between turns it comes to the pane that is shown; in a
/// turn it is left to finish it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_agent_kept_without_a_pane_comes_to_the_pane_that_is_shown_but_not_out_of_a_turn() {
    let state = test_state();
    for kind in NO_LEASE {
        let Some(agent) = Agent::new(kind) else { return };
        let kept = agent.pane(&state, None);
        assert_eq!(show(&state, &kept), "running", "{kind}");
        change(&state, &kept, serde_json::json!({ "agent:parked": true }));
        let closed = agent.pane(&state, Some(&kept));
        let shown = || async {
            show_pane(&state, &RpcContext::default(), serde_json::json!({ "blockid": closed, "tabid": "t", "forcerestart": false })).await.unwrap();
            (status(&kept), status(&closed))
        };

        in_a_turn(&kept, true);
        assert_eq!(shown().await, ("running".to_string(), "done".to_string()), "{kind}: its turn is not cut off");
        assert!(message(&state, &closed).await.is_err(), "{kind}");
        assert_eq!(agent.starts(1).await, 1, "{kind}: the same process");

        in_a_turn(&kept, false);
        assert_eq!(shown().await, ("done".to_string(), "running".to_string()), "{kind}: it came here");
        assert!(!says_open_elsewhere(&state, &closed) && says_open_elsewhere(&state, &kept), "{kind}");
        assert_eq!(agent.starts(2).await, 2, "{kind}");
        end(&[&closed, &kept]);
    }
}

/// Three panes of one agent say that a fourth has it, which was closed with the agent kept. The first one shown gets it. The
/// other two still named the closed pane: shown, or with a message, they leave the agent where it runs now and say where that
/// is, in a turn or not. Move here is what brings it to one of them.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_agent_that_left_the_closed_pane_is_not_taken_from_the_pane_it_went_to() {
    let state = test_state();
    for kind in NO_LEASE {
        let Some(agent) = Agent::new(kind) else { return };
        let kept = agent.pane(&state, None);
        assert_eq!(show(&state, &kept), "running", "{kind}");
        assert_eq!(agent.starts(1).await, 1, "{kind}: it is up before it is taken");
        change(&state, &kept, serde_json::json!({ "agent:parked": true }));
        let [has_it, shown, asked] = [(); 3].map(|_| agent.pane(&state, Some(&kept)));
        let show_it = |id: String| {
            let state = state.clone();
            async move { show_pane(&state, &RpcContext::default(), serde_json::json!({ "blockid": id, "tabid": "t", "forcerestart": false })).await.unwrap() }
        };
        show_it(has_it.clone()).await;
        assert_eq!((status(&kept).as_str(), status(&has_it).as_str()), ("done", "running"), "{kind}: it came to the first one shown");
        assert_eq!(agent.starts(2).await, 2, "{kind}");

        show(&state, &asked);
        for in_turn in [true, false] {
            in_a_turn(&has_it, in_turn);
            for pane in [&shown, &asked] {
                change(&state, pane, serde_json::json!({ "agent:last_failure": { "code": "open_in_other_pane", "holderBlockId": kept } }));
            }
            show_it(shown.clone()).await;
            let refused = message(&state, &asked).await.unwrap_err();
            assert!(refused.contains("already open in another pane"), "{kind}: {refused}");
            for pane in [&shown, &asked] {
                assert_eq!((status(&has_it).as_str(), status(pane).as_str()), ("running", "done"), "{kind}, in a turn: {in_turn}");
                let says = blockcontroller::one_live_pane::named_holder(&state.mstore.must_get::<Block>(pane).unwrap().meta);
                assert_eq!(says.as_deref(), Some(has_it.as_str()), "{kind}: it says where the agent is now");
            }
        }
        assert_eq!(agent.starts(2).await, 2, "{kind}: the same process");

        let moved = crate::server::agent_move_here::move_here(&state, &shown).await.unwrap();
        assert_eq!((moved.from_block.as_deref(), status(&shown).as_str()), (Some(has_it.as_str()), "running"), "{kind}");
        end(&[&shown, &asked, &has_it, &kept]);
    }
}

/// `agent.send` to an agent whose process ended after its pane was shown. Handed to another computer since, it is not started
/// here again; brought back, the message starts it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_agent_handed_to_another_computer_is_not_started_by_a_message_sent_to_it() {
    use crate::registry::{DefinitionStore, Handover};
    let send = |id: &str| crate::backend::rpc_types::CommandAgentSendData { block_id: id.to_string(), message: "hello".to_string() };
    for kind in NO_LEASE {
        let Some(agent) = Agent::new(kind) else { return };
        let (state, other_channel, shared) = (test_state(), test_state(), tempfile::tempdir().unwrap());
        // Its shared record, made by another channel: this one has no account to ask for.
        let records = std::sync::Arc::new(DefinitionStore::open(shared.path().join("definitions")).unwrap());
        other_channel.mstore.set_def_registry(records.clone());
        other_channel.mstore.agent_def_insert(&mut crate::backend::storage::agents::test_agent_def(&agent.uid, "Wanderer", "claude", "host", 1, "")).unwrap();
        state.mstore.set_def_registry(records);

        let pane = agent.pane(&state, None);
        assert_eq!(show(&state, &pane), "running", "{kind}");
        assert_eq!(agent.starts(1).await, 1, "{kind}");
        let crash = agent.dir.path().join("crash");
        std::fs::write(&crash, "").unwrap();
        until_status(&pane, "done").await;
        std::fs::remove_file(crash).unwrap();

        let mark = Handover { state: Handover::MOVED.to_string(), to: "Stockroom".into(), at_ms: 1, manifest_hash: String::new() };
        state.mstore.agent_handover_set(&agent.uid, Some(&mark)).unwrap();
        let refused = crate::server::app_api::agent_io::agent_send(&state, send(&pane)).await.unwrap_err();
        assert!(refused.contains("Stockroom"), "{kind}: {refused}");
        assert_eq!((status(&pane).as_str(), agent.starts(1).await), ("done", 1), "{kind}");

        state.mstore.agent_handover_set(&agent.uid, None).unwrap();
        crate::server::app_api::agent_io::agent_send(&state, send(&pane)).await.unwrap_or_else(|e| panic!("{kind}: {e}"));
        assert_eq!(agent.starts(2).await, 2, "{kind}: brought back");
        end(&[&pane]);
    }
}

fn change(state: &AppState, id: &str, meta: serde_json::Value) {
    update_object_meta(&state.mstore, &format!("block:{id}"), &serde_json::from_value(meta).unwrap()).unwrap();
}

/// Move here: the other pane's turn may finish, its process ends, the agent runs here, and each pane says so.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn move_here_waits_for_the_turn_and_then_runs_the_agent_here() {
    let state = test_state();
    for kind in NO_LEASE {
        let Some(agent) = Agent::new(kind) else { return };
        let holder = agent.pane(&state, None);
        assert_eq!(show(&state, &holder), "running", "{kind}");
        let here = agent.pane(&state, Some(&holder));
        assert_eq!(show(&state, &here), "done", "{kind}");

        in_a_turn(&holder, true);
        let moving = tokio::spawn({
            let (state, here) = (state.clone(), here.clone());
            async move { crate::server::agent_move_here::move_here(&state, &here).await }
        });
        tokio::time::sleep(std::time::Duration::from_millis(400)).await;
        assert_eq!((status(&holder), moving.is_finished()), ("running".to_string(), false), "{kind}: the turn goes on");
        in_a_turn(&holder, false);

        assert_eq!(moving.await.unwrap().unwrap().from_block.as_deref(), Some(holder.as_str()), "{kind}");
        assert_eq!((status(&holder), status(&here)), ("done".to_string(), "running".to_string()), "{kind}");
        assert!(!says_open_elsewhere(&state, &here) && says_open_elsewhere(&state, &holder), "{kind}");
        assert_eq!(crate::server::app_api::agent_attach::desired_of(&state.mstore.must_get::<Block>(&here).unwrap()).as_deref(), Some("running"), "{kind}");
        assert_eq!(agent.starts(2).await, 2, "{kind}: one process there, then one here");
        end(&[&here, &holder]);
    }
}

/// A pane says that it is done as soon as it is told to stop, and its process ends after that. The agent runs there until it
/// has: Move here waits for it, and a message to another pane does too, so that no two processes have one session.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_agent_is_not_started_here_before_its_process_there_has_ended() {
    let state = test_state();
    for kind in ["acp", "msp", "app-server", "subprocess"] {
        for asked in ["Move here", "a message after a stop"] {
            let Some(agent) = Agent::new(kind) else { return };
            let holder = agent.pane(&state, None);
            show(&state, &holder);
            if kind == "subprocess" {
                message(&state, &holder).await.unwrap();
            }
            assert_eq!((status(&holder).as_str(), agent.starts(1).await), ("running", 1), "{kind}");
            let first: u32 = std::fs::read_to_string(agent.dir.path().join("starts")).unwrap().trim().parse().unwrap();
            let gone = || !crate::backend::reactive::registry::pid_alive(first);
            let here = agent.pane(&state, Some(&holder));
            show(&state, &here);

            if asked == "Move here" {
                in_a_turn(&holder, false);
                crate::server::agent_move_here::move_here(&state, &here).await.unwrap();
            } else {
                blockcontroller::get_controller(&holder).unwrap().stop(true, "done").unwrap();
                assert_eq!(status(&holder), "done", "{kind}");
                let runs_in = blockcontroller::one_live_pane::runs_in(&state.mstore, &agent.uid, &here);
                assert!(runs_in.as_deref() == Some(holder.as_str()) || gone(), "{kind}: its process has not ended");
            }
            if asked != "Move here" || kind == "subprocess" {
                message(&state, &here).await.unwrap_or_else(|e| panic!("{kind}, {asked}: {e}"));
            }
            assert_eq!((status(&here).as_str(), agent.starts(2).await), ("running", 2), "{kind}, {asked}");
            assert!(!agent.dir.path().join("overlap").exists(), "{kind}, {asked}: two processes of the agent at one time");
            end(&[&here, &holder]);
        }
    }
}

/// A message typed behind a turn waits in srv for these two kinds. Move here brings it along: it is in the agent's draft and
/// told to the window, once, and not left in a pane that runs nothing more. The same when the pane was closed with the agent
/// kept, and the agent comes to the pane that is shown.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_message_that_waits_behind_a_turn_comes_along_to_the_pane_the_agent_goes_to() {
    let state = test_state();
    let told = std::sync::Arc::new(std::sync::Mutex::new(Vec::<(String, Vec<String>)>::new()));
    let sink = told.clone();
    state.broker.add_observer(std::sync::Arc::new(move |e: &crate::backend::mps::MuxEvent| {
        if e.event == crate::backend::mps::EVENT_AGENT_WORDS_RETURNED {
            let e: crate::backend::mps_events::WordsReturnedEvent = serde_json::from_value(e.data.clone().unwrap()).unwrap();
            sink.lock().unwrap().push((e.to_block, e.messages.into_iter().map(|m| m.text).collect()));
        }
    }));
    for kind in ["subprocess", "app-server"] {
        for asked in ["Move here", "shown"] {
            let Some(agent) = Agent::new(kind) else { return };
            let holder = agent.pane(&state, None);
            show(&state, &holder);
            if kind == "subprocess" {
                message(&state, &holder).await.unwrap();
            }
            assert_eq!(agent.starts(1).await, 1, "{kind}");
            message(&state, &holder).await.unwrap();
            // A draft is kept for an agent with a row. With one, a turn asks for an account, which the stand-in has none of.
            named(&state, &agent);
            let here = agent.pane(&state, Some(&holder));

            in_a_turn(&holder, false);
            if asked == "Move here" {
                crate::server::agent_move_here::move_here(&state, &here).await.unwrap();
            } else {
                change(&state, &holder, serde_json::json!({ "agent:parked": true }));
                show_pane(&state, &RpcContext::default(), serde_json::json!({ "blockid": here, "tabid": "t", "forcerestart": false })).await.unwrap();
            }
            assert_eq!(state.mstore.input_draft_get(&agent.uid).unwrap().as_deref(), Some("hello"), "{kind}, {asked}");
            assert_eq!(std::mem::take(&mut *told.lock().unwrap()), [(here.clone(), vec!["hello".to_string()])], "{kind}, {asked}");
            assert!(blockcontroller::get_controller(&holder).unwrap().take_waiting_typed().is_empty(), "{kind}, {asked}");
            end(&[&here, &holder]);
        }
    }
}

/// A message from another agent for pane `id`, the whole way one goes to an agent that is not in a turn it can join.
async fn from_agent(state: &AppState, id: &str, text: &str) {
    use crate::server::agent_handlers::{run_agent_turn, AgentTurnDeps, TurnRegistration};
    let from = crate::backend::message_origin::MessageOrigin::from_sender("agent1");
    run_agent_turn(&AgentTurnDeps::from_state(state), id.to_string(), text.to_string(), None, TurnRegistration::Skip, from, Vec::new()).await.unwrap();
}

/// Two messages from another agent and one the person typed wait in the pane the agent leaves. The typed one goes to the
/// message box. The other two go to the agent in its new pane, in order, each once and with the marker they came with; one it
/// can't take there waits for it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn messages_from_other_agents_that_wait_go_to_the_agent_in_its_new_pane() {
    use blockcontroller::waiting_others;
    let state = test_state();
    let told = std::sync::Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
    let sink = told.clone();
    state.broker.add_observer(std::sync::Arc::new(move |e: &crate::backend::mps::MuxEvent| {
        if e.event == crate::backend::mps::EVENT_AGENT_WORDS_RETURNED {
            let e: crate::backend::mps_events::WordsReturnedEvent = serde_json::from_value(e.data.clone().unwrap()).unwrap();
            sink.lock().unwrap().extend(e.messages.into_iter().map(|m| m.text));
        }
    }));
    let sent = ["[JEKT:FROM=agent1 TO=me MSGID=m1]\nfirst", "[JEKT:FROM=agent1 TO=me MSGID=m2]\nsecond"];
    for kind in ["acp", "msp", "app-server", "subprocess"] {
        for signed_out in [false, true] {
            let case = format!("{kind}, signed out: {signed_out}");
            let Some(agent) = Agent::new(kind) else { return };
            let holder = agent.pane(&state, None);
            show(&state, &holder);
            if kind == "subprocess" {
                message(&state, &holder).await.unwrap();
            }
            assert_eq!(agent.starts(1).await, 1, "{case}");
            from_agent(&state, &holder, sent[0]).await;
            message(&state, &holder).await.unwrap();
            from_agent(&state, &holder, sent[1]).await;
            // With a row, a turn asks for an account, which the stand-in has none of.
            if signed_out {
                named(&state, &agent);
            }
            let here = agent.pane(&state, Some(&holder));
            show(&state, &here);

            in_a_turn(&holder, false);
            crate::server::agent_move_here::move_here(&state, &here).await.unwrap();
            assert_eq!(std::mem::take(&mut *told.lock().unwrap()), ["hello"], "{case}: what the person typed, and nothing else");
            let left = blockcontroller::get_controller(&holder).unwrap().take_waiting_others();
            assert!(left.is_empty(), "{case}: {left:?}");

            // The first starts a process of its own where each turn is one, and the others wait there for theirs.
            let waits_there = if signed_out { 0 } else if kind == "subprocess" { 1 } else { 2 };
            let mut there = Vec::new();
            for _ in 0..200 {
                there.extend(blockcontroller::get_controller(&here).map(|c| c.take_waiting_others()).unwrap_or_default());
                if there.len() >= waits_there && (signed_out || waiting_others::next_for(&agent.uid).is_none()) {
                    break;
                }
                tokio::time::sleep(std::time::Duration::from_millis(25)).await;
            }
            tokio::time::sleep(std::time::Duration::from_millis(200)).await;
            there.extend(blockcontroller::get_controller(&here).map(|c| c.take_waiting_others()).unwrap_or_default());
            let texts: Vec<&str> = there.iter().map(|m| m.text.as_str()).collect();
            assert_eq!(texts, sent[2 - waits_there..], "{case}");
            if signed_out {
                for text in sent {
                    let next = waiting_others::next_for(&agent.uid).unwrap_or_else(|| panic!("{case}: {text} is gone"));
                    assert_eq!(next.text, text, "{case}: it waits for the agent");
                    waiting_others::given(&agent.uid, &next);
                }
            }
            assert_eq!(waiting_others::next_for(&agent.uid), None, "{case}: each once");
            assert_eq!(told.lock().unwrap().len(), 0, "{case}");
            end(&[&here, &holder]);
        }
    }
}

/// Codex app-server's stand-in: it answers everything it is asked, and refuses every turn.
const REFUSES_TURNS: &str = r#"const fs = require("fs"); fs.appendFileSync(__dirname + "/starts", process.pid + "\n");
require("readline").createInterface({ input: process.stdin }).on("line", (line) => {
  const { id, method, params } = JSON.parse(line);
  if (id === undefined) return;
  const answer = method === "turn/start" ? { error: { code: -32000, message: "no turn now" } } : { result: { thread: { id: params.threadId || "t" } } };
  console.log(JSON.stringify({ id, ...answer }));
  if (method === "turn/start") fs.writeFileSync(__dirname + "/refused", "");
}).on("close", () => process.exit(0));"#;

/// A turn that Codex refuses ends the turn and not the process: the pane still runs the agent, and another one does not start it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_pane_whose_turn_was_refused_still_runs_its_agent() {
    let state = test_state();
    let Some(agent) = Agent::new("app-server") else { return };
    std::fs::write(agent.dir.path().join("cli.js"), REFUSES_TURNS).unwrap();
    let (first, second) = (agent.pane(&state, None), agent.pane(&state, None));
    assert_eq!(show(&state, &first), "running");
    message(&state, &first).await.unwrap();
    let over = || agent.dir.path().join("refused").exists() && !blockcontroller::get_block_controller_status(&first).unwrap().turn_active;
    for _ in 0..400 {
        if over() {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(25)).await;
    }
    assert!(over(), "the turn was refused and is over");
    tokio::time::sleep(std::time::Duration::from_millis(200)).await;

    assert_eq!(show(&state, &second), "done", "it is open in the first pane");
    assert!(message(&state, &second).await.unwrap_err().contains("already open in another pane"));
    assert_eq!((status(&first).as_str(), agent.starts(1).await), ("running", 1));
    message(&state, &first).await.expect("the first pane goes on with the same process");
    assert_eq!(agent.starts(1).await, 1);
    end(&[&first, &second]);
}

/// The agent comes to another pane, with Move here or because the pane that had it was closed. What another agent sends it
/// right after, with nothing typed in between, goes to the pane it is in now.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn messages_go_to_the_pane_the_agent_came_to() {
    use crate::backend::reactive::registry;
    let state = test_state();
    for kind in ["acp", "msp", "app-server", "subprocess"] {
        for closed in [false, true] {
            let Some(agent) = Agent::new(kind) else { return };
            let name = format!("Mover-{}", &agent.uid[4..12]);
            let holder = agent.pane(&state, None);
            change(&state, &holder, serde_json::json!({ "agentName": name }));
            show(&state, &holder);
            let block = state.mstore.must_get::<Block>(&holder).unwrap();
            crate::server::agent_handlers::turn_steps::register_turn_agent(&block, &holder, "http://127.0.0.1:1", None, Some(&agent.uid));
            assert_eq!(state.reactive_handler.block_for_uid(&agent.uid).as_deref(), Some(holder.as_str()), "{kind}: it had a turn there");

            let here = agent.pane(&state, Some(&holder));
            change(&state, &here, serde_json::json!({ "agentName": name }));
            show(&state, &here);
            if closed {
                change(&state, &holder, serde_json::json!({ "agent:parked": true }));
                show_pane(&state, &RpcContext::default(), serde_json::json!({ "blockid": here, "tabid": "t", "forcerestart": false })).await.unwrap();
            } else {
                crate::server::agent_move_here::move_here(&state, &here).await.unwrap();
            }

            let address = state.reactive_handler.block_for_uid(&agent.uid);
            assert_eq!(address.as_deref(), Some(here.as_str()), "{kind}, closed: {closed}");
            assert_eq!(state.reactive_handler.get_agent(&name).map(|a| a.block_id).as_deref(), Some(here.as_str()), "{kind}, closed: {closed}: by name");
            assert!(state.reactive_handler.names_for_block(&holder).is_empty(), "{kind}, closed: {closed}");
            let filed = registry::lookup(&crate::backend::base::get_mux_data_dir(), &name).map(|a| a.block_id);
            assert_eq!(filed.as_deref(), Some(here.as_str()), "{kind}, closed: {closed}: for the other instances");
            message(&state, &address.unwrap()).await.unwrap_or_else(|e| panic!("{kind}, closed: {closed}: {e}"));
            assert!(!says_open_elsewhere(&state, &here) && status(&holder) != "running", "{kind}, closed: {closed}");
            state.reactive_handler.unregister_block(&here);
            end(&[&here, &holder]);
        }
    }
}

/// A pane's window asks that the pane be its agent's address, as it does whenever it shows one. Whether it is now.
async fn asks_for_the_address(state: &AppState, name: &str, id: &str) -> bool {
    let req = serde_json::from_value(serde_json::json!({ "agent_id": name, "block_id": id })).unwrap();
    crate::server::reactive::handle_reactive_register(axum::extract::State(state.clone()), None, axum::Json(req)).await.status().is_success()
}

/// The agent with a row of its own, which gives it a name.
fn named(state: &AppState, agent: &Agent) -> String {
    let name = format!("Starter-{}", &agent.uid[4..12]);
    let mut def = crate::backend::storage::agents::test_agent_def(&agent.uid, &name, "claude", "agent", 1, "");
    def.slug = name.to_lowercase();
    state.mstore.agent_def_insert(&mut def).unwrap();
    name
}

/// AgentMux was started again with a duplicate: nothing is registered, and the windows of both panes ask, in either order. The
/// address is the pane that has the agent, also before its own window has asked, and what another agent sends goes there.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn after_a_restart_the_agents_address_is_the_pane_that_has_it() {
    let state = test_state();
    for kind in ["persistent", "acp", "msp", "app-server", "subprocess"] {
        for duplicate_first in [true, false] {
            let Some(agent) = Agent::new(kind) else { return };
            let name = named(&state, &agent);
            let holder = agent.pane(&state, None);
            let duplicate = agent.pane(&state, Some(&holder));
            for id in [&holder, &duplicate] {
                change(&state, id, serde_json::json!({ "agentName": name }));
            }
            let address = || state.reactive_handler.block_for_uid(&agent.uid);
            let case = format!("{kind}, the duplicate asks first: {duplicate_first}");

            if duplicate_first {
                assert!(!asks_for_the_address(&state, &name, &duplicate).await, "{case}");
                assert_eq!(address().as_deref(), Some(holder.as_str()), "{case}: before the window of its pane has asked");
            }
            assert!(asks_for_the_address(&state, &name, &holder).await, "{case}");
            if NO_LEASE.contains(&kind) {
                assert_eq!(show(&state, &holder), "running", "{case}");
            }
            assert!(!asks_for_the_address(&state, &name, &duplicate).await, "{case}");
            assert_eq!(address().as_deref(), Some(holder.as_str()), "{case}");
            assert_eq!(state.reactive_handler.get_agent(&name).map(|a| a.block_id).as_deref(), Some(holder.as_str()), "{case}: by name");
            assert!(state.reactive_handler.names_for_block(&duplicate).is_empty(), "{case}");

            // The pane that had it is gone: the duplicate is an ordinary pane, and the address is its to have.
            state.reactive_handler.unregister_block(&holder);
            end(&[&holder]);
            state.mstore.delete::<Block>(&holder).unwrap();
            assert!(asks_for_the_address(&state, &name, &duplicate).await, "{case}: with the other pane gone");
            assert_eq!(address().as_deref(), Some(duplicate.as_str()), "{case}");
            state.reactive_handler.unregister_block(&duplicate);
            end(&[&duplicate]);
        }
    }
}

/// Two panes of an agent, and neither says where it is. The window of the one that will not run it asks first and gets the
/// address. Once the agent runs, the address is the pane it runs in, whichever asked first, with nothing typed.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn once_the_agent_runs_its_address_is_that_pane_whoever_asked_first() {
    let state = test_state();
    for kind in NO_LEASE {
        for other_first in [true, false] {
            let Some(agent) = Agent::new(kind) else { return };
            let name = named(&state, &agent);
            let (runs, other) = (agent.pane(&state, None), agent.pane(&state, None));
            for id in [&runs, &other] {
                change(&state, id, serde_json::json!({ "agentName": name }));
            }
            let address = || state.reactive_handler.block_for_uid(&agent.uid);
            let case = format!("{kind}, the other pane asks first: {other_first}");

            let first = if other_first { &other } else { &runs };
            assert!(asks_for_the_address(&state, &name, first).await, "{case}");
            assert_eq!(address().as_deref(), Some(first.as_str()), "{case}: nothing runs yet");
            assert_eq!(show(&state, &runs), "running", "{case}");
            assert_eq!(address().as_deref(), Some(runs.as_str()), "{case}: it runs");
            assert_eq!(state.reactive_handler.get_agent(&name).map(|a| a.block_id).as_deref(), Some(runs.as_str()), "{case}: by name");
            assert!(!asks_for_the_address(&state, &name, &other).await, "{case}: the other one asks again");
            assert_eq!(address().as_deref(), Some(runs.as_str()), "{case}");
            state.reactive_handler.unregister_block(&runs);
            end(&[&runs, &other]);
        }
    }
}

/// Move here in a pane whose agent runs nowhere: there is nothing to stop, and the agent is this pane's from now on.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn move_here_of_an_agent_that_runs_nowhere_makes_it_this_panes() {
    let state = test_state();
    for kind in ["acp", "msp", "app-server", "subprocess"] {
        let Some(agent) = Agent::new(kind) else { return };
        let holder = agent.pane(&state, None);
        let here = agent.pane(&state, Some(&holder));
        let moved = crate::server::agent_move_here::move_here(&state, &here).await.unwrap();
        assert_eq!(moved.from_block.as_deref(), Some(holder.as_str()), "{kind}");
        assert!(!says_open_elsewhere(&state, &here) && says_open_elsewhere(&state, &holder), "{kind}");
        end(&[&here, &holder]);
    }
}

#[path = "carried_messages_tests.rs"]
mod carried_messages;

#[path = "leaving_pane_tests.rs"]
mod leaving_pane;
