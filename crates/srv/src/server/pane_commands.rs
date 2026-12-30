// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The window's own calls on agent panes: `agent.pane.unregister`, `agent.takeover` and `agent.move-here`, and on a move to
//! another computer: `agent.move-to-computer`, `agent.bring-back` and `agent.move-status` (the person's own path).
//! Over HTTP an agent can do both for its own panes with its token (`pane_binding`); the
//! window has no token, so it asks over its socket, and srv answers only a connection the
//! host has proven is the AgentMux window.

use std::sync::Arc;

use axum::body::to_bytes;
use axum::response::Response;
use serde_json::Value;

use crate::backend::rpc::engine::WshRpcEngine;
use crate::backend::rpc_types::{
    AgentMoveAnswer, AgentPaneUnregisterResult, AgentTakeoverResult, CommandAgentBringBackData, CommandAgentMoveHereData,
    CommandAgentMoveStatusData, CommandAgentMoveToComputerData, CommandAgentPaneUnregisterData, CommandAgentRetireData, CommandAgentTakeoverData,
    COMMAND_AGENT_BRING_BACK, COMMAND_AGENT_MOVE_HERE, COMMAND_AGENT_MOVE_STATUS, COMMAND_AGENT_MOVE_TO_COMPUTER, COMMAND_AGENT_RETIRE,
    COMMAND_AGENT_PANE_UNREGISTER, COMMAND_AGENT_TAKEOVER,
};

use super::agent_move_here::move_here;
use super::app_api::{agent_handover, agent_move, agent_retire};
use super::agent_takeover::{take_over, TakeoverRequest};
use super::reactive::{unregister_pane, UnregisterRequest};
use super::AppState;

/// What an HTTP handler answered, as the RPC's result: its body when it succeeded, its `error` when it did not.
async fn answer(response: Response) -> Result<Value, String> {
    let status = response.status();
    let bytes = to_bytes(response.into_body(), usize::MAX).await.map_err(|e| e.to_string())?;
    let body: Value = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
    if status.is_success() {
        Ok(body)
    } else {
        Err(body["error"].as_str().map(str::to_string).unwrap_or_else(|| format!("HTTP {status}")))
    }
}

pub fn register(engine: &Arc<WshRpcEngine>, state: &AppState) {
    let unregister_state = state.clone();
    engine.register_typed(COMMAND_AGENT_PANE_UNREGISTER, move |cmd: CommandAgentPaneUnregisterData, ctx| {
        let state = unregister_state.clone();
        async move {
            ctx.operator_only("only the operator's window unregisters a pane")?;
            let request = UnregisterRequest { agent_id: cmd.agent_id, block_id: cmd.block_id, explicit: cmd.explicit.unwrap_or(false) };
            let body = answer(unregister_pane(&state, request).await).await?;
            Ok(AgentPaneUnregisterResult { success: body["success"].as_bool().unwrap_or(false) })
        }
    });
    let takeover_state = state.clone();
    engine.register_typed(COMMAND_AGENT_TAKEOVER, move |cmd: CommandAgentTakeoverData, ctx| {
        let state = takeover_state.clone();
        async move {
            ctx.operator_only("only the operator's window takes an agent over")?;
            let body = answer(take_over(&state, None, TakeoverRequest { block_id: cmd.block_id }).await).await?;
            Ok(AgentTakeoverResult {
                released: body["released"].as_bool().unwrap_or(false),
                from_channel: body["from_channel"].as_str().map(str::to_string),
            })
        }
    });
    let move_state = state.clone();
    engine.register_typed(COMMAND_AGENT_MOVE_HERE, move |cmd: CommandAgentMoveHereData, ctx| {
        let state = move_state.clone();
        async move {
            ctx.operator_only("only the operator's window moves an agent between panes")?;
            move_here(&state, &cmd.block_id).await
        }
    });
    // A person's own move, through the same handlers an agent's request reaches, with no agent token: the handler acts through the
    // named agent's leader and refuses a request that names none.
    let to_state = state.clone();
    engine.register_typed(COMMAND_AGENT_MOVE_TO_COMPUTER, move |cmd: CommandAgentMoveToComputerData, ctx| {
        let state = to_state.clone();
        async move {
            ctx.operator_only("only the operator's window moves an agent to another computer")?;
            let req = serde_json::json!({ "agent": cmd.agent, "host": cmd.host, "dry_run": cmd.dry_run.unwrap_or(false), "resume": cmd.resume.unwrap_or(false) });
            let req = serde_json::from_value(req).map_err(|e| e.to_string())?;
            Ok(AgentMoveAnswer { answer: answer(agent_move::handle_agent_move(axum::extract::State(state), None, axum::Json(req)).await).await? })
        }
    });
    let back_state = state.clone();
    engine.register_typed(COMMAND_AGENT_BRING_BACK, move |cmd: CommandAgentBringBackData, ctx| {
        let state = back_state.clone();
        async move {
            ctx.operator_only("only the operator's window brings an agent back")?;
            let req = serde_json::from_value(serde_json::json!({ "agent": cmd.agent, "force": cmd.force.unwrap_or(false) })).map_err(|e| e.to_string())?;
            Ok(AgentMoveAnswer { answer: answer(agent_handover::handle_agent_bring_back(axum::extract::State(state), None, axum::Json(req)).await).await? })
        }
    });
    let retire_state = state.clone();
    engine.register_typed(COMMAND_AGENT_RETIRE, move |cmd: CommandAgentRetireData, ctx| {
        let state = retire_state.clone();
        async move {
            ctx.operator_only("only the operator's window keeps or restores a retired agent")?;
            if !matches!(cmd.step.as_str(), "retired" | "retire_keep" | "retire_restore") {
                return Err(format!("agent.retire: {:?} is not a step the window takes (retired, retire_keep, retire_restore)", cmd.step));
            }
            let req = serde_json::from_value(serde_json::json!({ "step": cmd.step, "agent": cmd.agent })).map_err(|e| e.to_string())?;
            Ok(AgentMoveAnswer { answer: answer(agent_retire::handle_agent_retire(axum::extract::State(state), None, axum::Json(req)).await).await? })
        }
    });
    let status_state = state.clone();
    engine.register_typed(COMMAND_AGENT_MOVE_STATUS, move |cmd: CommandAgentMoveStatusData, ctx| {
        let state = status_state.clone();
        async move {
            ctx.operator_only("only the operator's window asks where a move stands")?;
            let req = serde_json::from_value(serde_json::json!({ "agent": cmd.agent })).map_err(|e| e.to_string())?;
            Ok(AgentMoveAnswer { answer: answer(agent_handover::handle_agent_move_status(axum::extract::State(state), None, axum::Json(req)).await).await? })
        }
    });
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use crate::backend::rpc::engine::WshRpcEngine;
    use crate::backend::rpc_types::{RpcContext, RpcMessage};
    use crate::server::reactive::{unregister_pane, UnregisterRequest};
    use crate::server::tests::test_state;
    use crate::server::AppState;

    async fn call(ctx: RpcContext, command: &str, data: serde_json::Value) -> Result<serde_json::Value, String> {
        let state = test_state();
        let (engine, mut rx) = WshRpcEngine::new();
        super::register(&engine, &state);
        engine.set_rpc_context(ctx);
        engine.handle_message(RpcMessage { command: command.to_string(), reqid: "r".to_string(), data: Some(data), ..Default::default() });
        let resp = tokio::time::timeout(std::time::Duration::from_secs(10), rx.recv()).await.unwrap().unwrap();
        if resp.error.is_empty() {
            Ok(resp.data.unwrap_or_default())
        } else {
            Err(resp.error)
        }
    }

    /// Only the window the host proved unregisters a pane or takes an agent over; an agent's connection and an unproven one are refused.
    #[tokio::test]
    async fn only_the_operators_window_unregisters_or_takes_over() {
        let agent = RpcContext { agent_id: "pc-alpha".to_string(), ..Default::default() };
        for (command, data) in [
            ("agent.pane.unregister", json!({ "agent_id": "pc-x", "block_id": "pc-block" })),
            ("agent.takeover", json!({ "block_id": "pc-block" })),
            ("agent.move-here", json!({ "block_id": "pc-block" })),
            ("agent.move-to-computer", json!({ "agent": "pc-x", "host": "elsewhere" })),
            ("agent.bring-back", json!({ "agent": "pc-x" })),
            ("agent.move-status", json!({ "agent": "pc-x" })),
        ] {
            for ctx in [agent.clone(), RpcContext::default()] {
                let e = call(ctx, command, data.clone()).await.unwrap_err();
                assert!(e.starts_with("FORBIDDEN: only the operator's window"), "{command}: {e}");
            }
        }
        let done = call(RpcContext::operator_for_tests(), "agent.pane.unregister", json!({ "agent_id": "pc-x", "block_id": "pc-block" })).await.unwrap();
        assert_eq!(done["success"], true, "{done}");
        let e = call(RpcContext::operator_for_tests(), "agent.takeover", json!({ "block_id": "pc-no-such-block" })).await.unwrap_err();
        assert!(e.contains("block not found"), "{e}");
    }

    /// The window's own move calls reach the same handlers an agent's request does, with no agent token: they act for a person, so a
    /// request must name an agent that exists here (the refusal is the handler's, not the window's).
    #[tokio::test]
    async fn the_windows_move_calls_reach_the_handlers_as_a_person() {
        for (command, data) in [
            ("agent.move-to-computer", json!({ "agent": "no-such-agent", "host": "elsewhere" })),
            ("agent.bring-back", json!({ "agent": "no-such-agent" })),
            ("agent.move-status", json!({ "agent": "no-such-agent" })),
        ] {
            let e = call(RpcContext::operator_for_tests(), command, data).await.unwrap_err();
            assert!(e.contains("no agent 'no-such-agent' on this machine"), "{command}: {e}");
        }
    }

    /// A controller with no process of its own that reports the status it is given.
    struct Reporting(String, &'static str);
    impl crate::backend::blockcontroller::Controller for Reporting {
        fn start(&self, _: crate::backend::obj::MetaMapType, _: Option<serde_json::Value>, _: bool) -> Result<(), String> {
            Ok(())
        }
        fn stop(&self, _: bool, _: &str) -> Result<(), String> {
            Ok(())
        }
        fn get_runtime_status(&self) -> crate::backend::blockcontroller::BlockControllerRuntimeStatus {
            crate::backend::blockcontroller::BlockControllerRuntimeStatus { blockid: self.0.clone(), shellprocstatus: self.1.to_string(), ..Default::default() }
        }
        fn send_input(&self, _: crate::backend::blockcontroller::BlockInputUnion, _: Option<u64>) -> Result<(), String> {
            Ok(())
        }
        fn controller_type(&self) -> &str {
            "stub"
        }
        fn block_id(&self) -> &str {
            &self.0
        }
        fn as_any(&self) -> &dyn std::any::Any {
            self
        }
    }

    /// A block of an agent, parked or not, whose controller reports `status`, registered under `uid`.
    fn registered_block(state: &AppState, uid: &str, parked: bool, status: &'static str) -> String {
        let mut meta = crate::backend::obj::MetaMapType::new();
        if parked {
            meta.insert(crate::persist_subscriber::parked::PARKED_META_KEY.to_string(), json!(true));
        }
        let mut block = crate::backend::obj::Block { oid: uuid::Uuid::new_v4().to_string(), meta, ..Default::default() };
        state.mstore.insert(&mut block).unwrap();
        crate::sagas::park_agents_tests::bind_agent(state, uid, &block.oid);
        crate::backend::blockcontroller::register_controller(&block.oid, std::sync::Arc::new(Reporting(block.oid.clone(), status)));
        state.reactive_handler.register_agent_full("pc-detached", &block.oid, None, 0, None, Some(uid), "t").unwrap();
        block.oid
    }

    async fn unregister(state: &AppState, block_id: &str, explicit: bool) {
        let request = UnregisterRequest { agent_id: "pc-detached".to_string(), block_id: block_id.to_string(), explicit };
        assert!(unregister_pane(state, request).await.status().is_success());
    }

    /// Detaching an agent unmounts its pane, which asks to unregister it; the agent stays, so it stays reachable on the
    /// same block, also between turns (a per-turn controller, as a container agent's, reads as done then). A person's own
    /// "stop receiving", a block that is no agent's pane and a stopped agent are still unregistered.
    #[tokio::test]
    async fn a_detached_agent_that_was_not_stopped_keeps_its_registration() {
        use crate::server::app_api::agent_attach::{set_desired, DESIRED_STOPPED};
        let state = test_state();
        let tag = uuid::Uuid::new_v4();
        let names = ["running", "between-turns", "shown", "stopped"].map(|n| format!("pc-{tag}-{n}"));
        let [running_uid, idle_uid, shown_uid, stopped_uid] = &names;
        let (running, done) = (crate::backend::blockcontroller::STATUS_RUNNING, crate::backend::blockcontroller::STATUS_DONE);
        let running_block = registered_block(&state, running_uid, true, running);
        let idle_block = registered_block(&state, idle_uid, true, done);
        let shown_block = registered_block(&state, shown_uid, false, running);
        let stopped_block = registered_block(&state, stopped_uid, true, done);
        set_desired(&state, &stopped_block, DESIRED_STOPPED);

        for block in [&running_block, &idle_block, &shown_block, &stopped_block] {
            unregister(&state, block, false).await;
        }

        let holds = |uid: &str| state.reactive_handler.has_uid_registration(uid);
        assert!(holds(running_uid), "the next message reaches the same process");
        assert_eq!(state.reactive_handler.get_agent(running_uid).unwrap().block_id, running_block);
        assert!(holds(idle_uid), "a per-turn agent between turns is idle, not stopped");
        assert!(!holds(shown_uid), "a block that is no agent's pane goes with its view");
        assert!(!holds(stopped_uid), "a stopped agent is not there to reach");

        unregister(&state, &running_block, true).await;
        assert!(!holds(running_uid), "a person's own stop is honoured");
    }

    /// The pane's × takes the pane out of the window first, so the view's unregister arrives before the close has parked
    /// the block. The agent runs on: it stays registered through the unregister and through the park.
    #[tokio::test]
    async fn closing_the_pane_of_an_agent_that_runs_on_leaves_it_registered() {
        use crate::sagas::park_agents_tests::{in_tab, seed_agent_block, seed_workspace};
        let state = test_state();
        let (_ws, tabs) = seed_workspace(&state, 1).await;
        let uid = format!("pc-{}", uuid::Uuid::new_v4().simple());
        let block = seed_agent_block(&state, &tabs[0], &uid).await;
        running_and_registered(&state, &block, &uid);

        unregister(&state, &block, false).await;
        assert!(state.reactive_handler.has_uid_registration(&uid), "the unregister came before the park");

        crate::sagas::close_pane::run(&state, vec![block.clone()]).await.unwrap();
        assert_eq!(in_tab(&state, &block).await.as_deref(), Some(""), "the close parked it");
        assert_eq!(state.reactive_handler.get_agent(&uid).unwrap().block_id, block, "a message still reaches it");
    }

    /// What no close keeps goes with its view, as before: a terminal, an agent that was stopped, and any agent once
    /// `agents:always_available` is off.
    #[tokio::test]
    async fn a_view_that_goes_for_good_is_unregistered() {
        use crate::sagas::park_agents_tests::{seed_agent_block, seed_block, seed_workspace, set_always_available};
        use crate::server::app_api::agent_attach::{set_desired, DESIRED_STOPPED};
        let state = test_state();
        let (_ws, tabs) = seed_workspace(&state, 1).await;
        let tag = uuid::Uuid::new_v4().simple().to_string();
        let [term_uid, stopped_uid, off_uid] = ["term", "stopped", "off"].map(|n| format!("pc-{n}-{tag}"));
        let term = seed_block(&state, &tabs[0], json!({ "view": "term" })).await;
        let stopped = seed_agent_block(&state, &tabs[0], &stopped_uid).await;
        let off = seed_agent_block(&state, &tabs[0], &off_uid).await;
        for (block, uid) in [(&term, &term_uid), (&stopped, &stopped_uid), (&off, &off_uid)] {
            running_and_registered(&state, block, uid);
        }
        set_desired(&state, &stopped, DESIRED_STOPPED);

        unregister(&state, &term, false).await;
        unregister(&state, &stopped, false).await;
        set_always_available(&state, false);
        unregister(&state, &off, false).await;

        for (case, uid) in [("a terminal", &term_uid), ("a stopped agent", &stopped_uid), ("the setting off", &off_uid)] {
            assert!(!state.reactive_handler.has_uid_registration(uid), "{case}");
        }
    }

    /// The window also unregisters when a pane goes from one agent to another. The block is no longer the first agent's,
    /// so that goes through, also while the latest launch in the block is still the first agent's.
    #[tokio::test]
    async fn the_agent_a_pane_left_is_unregistered() {
        use crate::sagas::park_agents_tests::{bind_agent, seed_agent_block, seed_workspace};
        let state = test_state();
        let (_ws, tabs) = seed_workspace(&state, 1).await;
        let tag = uuid::Uuid::new_v4().simple().to_string();
        let [a, b] = ["a", "b"].map(|n| format!("pc-{n}-{tag}"));
        let [a_name, a_stable] = ["name", "stable"].map(|n| format!("{a}-{n}"));
        let block = seed_agent_block(&state, &tabs[0], &a).await;
        running_and_registered(&state, &block, &a);
        state.reactive_handler.register_agent_full(&a_name, &block, None, 0, Some(&a_stable), Some(&a), "t").unwrap();
        bind_agent(&state, &b, "pc-another-block");
        let mut pane = state.mstore.must_get::<crate::backend::obj::Block>(&block).unwrap();
        pane.meta.insert("agentId".to_string(), json!(b));
        state.mstore.update(&mut pane).unwrap();

        unregister(&state, &block, false).await;

        for name in [&a_name, &a_stable] {
            assert!(state.reactive_handler.get_agent(name).is_none(), "{name} must not reach the pane that is now {b}'s");
        }
        assert!(!state.reactive_handler.has_uid_registration(&a));
    }

    /// A close that deletes a block it would have kept drops the names only that block holds, registry file included.
    /// A quit keeps them: the agent comes back with the app.
    #[tokio::test]
    async fn a_block_deleted_by_its_close_takes_the_names_no_other_block_holds() {
        use crate::backend::reactive::registry;
        use crate::sagas::agent_teardown::{run, Policy};
        use crate::sagas::park_agents_tests::{seed_agent_block, seed_block, seed_workspace};
        let state = test_state();
        let (_ws, tabs) = seed_workspace(&state, 1).await;
        let uid = format!("pc-{}", uuid::Uuid::new_v4().simple());
        let [shared, own] = ["shared", "own"].map(|n| format!("{uid}-{n}"));
        let survivor = seed_agent_block(&state, &tabs[0], &uid).await;
        let extra = seed_block(&state, &tabs[0], json!({ "view": "agent", "agentId": uid })).await;
        state.reactive_handler.register_agent_full(&shared, &survivor, None, 0, None, Some(&uid), "t").unwrap();
        state.reactive_handler.register_agent_full(&shared, &extra, None, 0, Some(&own), None, "t").unwrap();
        let dir = crate::backend::base::get_mux_data_dir();
        for (name, block) in [(&shared, &survivor), (&own, &extra)] {
            registry::write(&dir, name, "http://127.0.0.1:1", block);
        }

        run(&state, &extra, Policy::close()).await;
        assert!(registry::lookup(&dir, &shared).is_some(), "the other block still answers to it");
        assert_eq!(state.reactive_handler.get_agent(&shared).unwrap().block_id, survivor);
        assert!(registry::lookup(&dir, &own).is_none(), "nothing answers to it any more");

        registry::write(&dir, &own, "http://127.0.0.1:1", &survivor);
        state.reactive_handler.register_agent_full(&shared, &survivor, None, 0, Some(&own), Some(&uid), "t").unwrap();
        run(&state, &survivor, Policy::app_exit()).await;
        assert!(registry::lookup(&dir, &shared).is_some() && registry::lookup(&dir, &own).is_some(), "a quit drops no name");

        state.reactive_handler.register_agent_full(&shared, &survivor, None, 0, Some(&own), Some(&uid), "t").unwrap();
        run(&state, &survivor, Policy::close()).await;
        assert!(registry::lookup(&dir, &shared).is_none() && registry::lookup(&dir, &own).is_none(), "the last block's names are gone");
    }

    fn running_and_registered(state: &AppState, block_id: &str, uid: &str) {
        let running = crate::backend::blockcontroller::STATUS_RUNNING;
        crate::backend::blockcontroller::register_controller(block_id, std::sync::Arc::new(Reporting(block_id.to_string(), running)));
        state.reactive_handler.register_agent_full("pc-detached", block_id, None, 0, None, Some(uid), "t").unwrap();
    }
}
