// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! `agent:memory:dreams_list` and `agent:memory:dream_get`: the Dreams record, read by the Memory pane
//! (docs/specs/SPEC_DREAMS_BACKGROUND_MEMORY_ORGANIZING_2026_11_27.md §9).
//!
//! `agent:memory:dream_apply`, `dream_reject` and `dream_revert` are what the person decides about a dream there.
//!
//! All are **window-only**, like adopting memory: an opened dream holds quotes from the agent's sessions and the text of
//! memory files, which is the person's to read and not another agent's.

use std::sync::Arc;

use crate::backend::rpc::engine::WshRpcEngine;
use crate::backend::rpc_types::{
    AgentMoveAnswer, CommandDreamGroupsData, COMMAND_DREAM_GROUPS, CommandDreamsMetricsData, CommandPollinationData, COMMAND_POLLINATION, CommandHistoryLayerData, CommandHistoryUndoPassData, COMMAND_DREAMS_METRICS, COMMAND_HISTORY_LAYER, COMMAND_HISTORY_UNDO_PASS, CommandDreamApplyData, CommandDreamGetData, CommandDreamNowData, CommandDreamRejectData, CommandDreamRevertData, CommandDreamsListData,
    DreamDecisionResult, DreamGetResult, DreamNowResult, DreamOpView, DreamsListResult, HistoryUndoPassResult, RpcContext, COMMAND_DREAMS_LIST,
    COMMAND_DREAM_APPLY, COMMAND_DREAM_GET, COMMAND_DREAM_NOW, COMMAND_DREAM_REJECT, COMMAND_DREAM_REVERT,
    CommandDreamAllData, CommandDreamAllPlanData, CommandDreamAllStopData, DreamAllPlan, DreamAllResult, COMMAND_DREAM_ALL,
    COMMAND_DREAM_ALL_PLAN, COMMAND_DREAM_ALL_STOP,
};
use crate::backend::storage::dreams::trigger;
use crate::server::app_api::{dream_all as all_agents, dream_run};
use crate::server::app_api::dream_exec::{dream_apply_impl, dream_reject_impl, dream_revert_impl, Ran};
use crate::server::app_api::dream_undo::{dream_apply_op_impl, dream_undo_op_impl, restore_preview};

use super::AppState;

const WHY: &str = "only the person reads the record of Dreams, in the Mind pane";
const WHY_POLLINATION: &str = "only the person reads the offers between agents, in the Mind pane";
const WHY_GROUPS: &str = "only the person reads which agents dream under which group, in the Mind pane";
const WHY_DECIDE: &str = "only the person decides about a dream, in the Mind pane";
/// The most dreams a page holds, and what a list with no limit returns.
const PAGE: u32 = 50;

fn dreams_list(state: &AppState, ctx: &RpcContext, cmd: CommandDreamsListData) -> Result<DreamsListResult, String> {
    ctx.operator_only(WHY)?;
    let before = match (cmd.before_ms, cmd.before_id.as_deref()) {
        (Some(ms), Some(id)) => Some((ms, id)),
        (None, None) => None,
        _ => return Err("agent:memory:dreams_list: before_ms and before_id come together".to_string()),
    };
    let dreams = state
        .id_store
        .dream_list(cmd.memory_kind.as_deref(), cmd.agent_id.as_deref(), before, cmd.limit.unwrap_or(PAGE).min(PAGE) as usize)
        .map_err(|e| format!("agent:memory:dreams_list: {e}"))?;
    Ok(DreamsListResult { dreams: dreams.into_iter().map(Into::into).collect(), second_model: super::app_api::dream_run::second_model_ready(state) })
}

/// The offers between agents (`app_api::dream_pollination::offers`), for the Pollination tab. A small indexed read, so it runs inline.
fn pollination(state: &AppState, ctx: &RpcContext, cmd: CommandPollinationData) -> Result<AgentMoveAnswer, String> {
    ctx.operator_only(WHY_POLLINATION)?;
    Ok(AgentMoveAnswer { answer: super::app_api::dream_pollination::offers(state, cmd.limit)? })
}

/// The dream groups with their previews (`app_api::dream_groups_view`). It reads the roster from the store, so it runs off the async threads.
async fn dream_groups(state: &AppState, ctx: &RpcContext, cmd: CommandDreamGroupsData) -> Result<AgentMoveAnswer, String> {
    ctx.operator_only(WHY_GROUPS)?;
    let s = state.clone();
    let answer = tokio::task::spawn_blocking(move || super::app_api::dream_groups_view::view(&s, cmd.draft.as_ref(), agentmux_common::time::now_ms()))
        .await
        .map_err(|e| format!("agent:memory:dream_groups: {e}"))?;
    Ok(AgentMoveAnswer { answer })
}

/// An agent's history layer (`app_api::dream_history::layer`). The store reads are small and indexed, so it runs inline.
fn history_layer(state: &AppState, ctx: &RpcContext, cmd: CommandHistoryLayerData) -> Result<AgentMoveAnswer, String> {
    ctx.operator_only(WHY)?;
    let answer = super::app_api::dream_history::layer(state, &cmd.agent_id, cmd.topic.as_deref())?;
    Ok(AgentMoveAnswer { answer })
}

/// Undo one pass of an agent's history (`agent:memory:history_undo_pass`). It writes only the history layer, so it runs inline.
fn history_undo_pass(state: &AppState, ctx: &RpcContext, cmd: CommandHistoryUndoPassData) -> Result<HistoryUndoPassResult, String> {
    ctx.operator_only(WHY)?;
    let undone = super::app_api::dream_history::undo_pass(state, &cmd.agent_id, &cmd.pass_id, agentmux_common::time::now_ms())?;
    Ok(HistoryUndoPassResult { undone })
}

/// The snapshots behind the metrics view (`app_api::dream_metrics`). It reads the memory folders when they are old, so it runs off the async threads.
async fn dreams_metrics(state: &AppState, ctx: &RpcContext, cmd: CommandDreamsMetricsData) -> Result<AgentMoveAnswer, String> {
    ctx.operator_only(WHY)?;
    let s = state.clone();
    let answer = tokio::task::spawn_blocking(move || {
        super::app_api::dream_metrics::metrics(&s, cmd.days, cmd.refresh.unwrap_or(false), agentmux_common::time::now_ms())
    })
    .await
    .map_err(|e| format!("agent:memory:dreams_metrics: {e}"))??;
    Ok(AgentMoveAnswer { answer })
}

fn dream_get(state: &AppState, ctx: &RpcContext, cmd: CommandDreamGetData) -> Result<DreamGetResult, String> {
    ctx.operator_only(WHY)?;
    let dream = state
        .id_store
        .dream_get(&cmd.id)
        .map_err(|e| format!("agent:memory:dream_get: {e}"))?
        .ok_or_else(|| format!("not-found: no dream {}", cmd.id))?;
    let ops = state.id_store.dream_ops(&cmd.id).map_err(|e| format!("agent:memory:dream_get: {e}"))?;
    let checks = state.id_store.dream_checks(&cmd.id).map_err(|e| format!("agent:memory:dream_get: {e}"))?;
    let undone = state.id_store.dream_undone(&cmd.id).map_err(|e| format!("agent:memory:dream_get: {e}"))?;
    let ops = ops
        .into_iter()
        .map(|o| {
            let (check, gone) = (checks.iter().find(|c| c.op_id == o.id), undone.contains(&o.id));
            DreamOpView::from(o).with_decision(check, gone)
        })
        .collect();
    Ok(DreamGetResult { dream: dream.into(), ops })
}

/// What the person decided, from the dream's state after it: the files a plan could not run on, or the new state.
fn decision(state: &AppState, id: &str, ran: Result<Ran, String>) -> Result<DreamDecisionResult, String> {
    let now = |state: &AppState| -> Result<String, String> {
        Ok(state.id_store.dream_get(id).map_err(|e| format!("store: {e}"))?.map(|d| d.state).unwrap_or_default())
    };
    match ran? {
        Ran::Done { steps } => Ok(DreamDecisionResult { state: now(state)?, steps: steps as u32, stale: Vec::new(), restore_plan: Vec::new() }),
        Ran::Stale(files) => Ok(DreamDecisionResult { state: now(state)?, steps: 0, stale: files, restore_plan: Vec::new() }),
    }
}

/// The three decisions run on a blocking thread: they read and write files and the record.
async fn decide(
    state: &AppState,
    ctx: &RpcContext,
    id: String,
    run: fn(&AppState, &str, &str, i64) -> Result<Ran, String>,
) -> Result<DreamDecisionResult, String> {
    ctx.operator_only(WHY_DECIDE)?;
    let s = state.clone();
    tokio::task::spawn_blocking(move || {
        let ran = run(&s, &id, trigger::PERSON, agentmux_common::time::now_ms());
        decision(&s, &id, ran)
    })
    .await
    .map_err(|e| format!("agent:memory:dream: {e}"))?
}

/// A decision about one operation of a dream: undo it, restore it, or apply it anyway. `then` reads what the answer also
/// carries, on the same blocking thread.
async fn decide_op(
    state: &AppState,
    ctx: &RpcContext,
    id: String,
    run: impl FnOnce(&AppState, &str, i64) -> Result<Ran, String> + Send + 'static,
    then: impl FnOnce(&AppState, &mut DreamDecisionResult) -> Result<(), String> + Send + 'static,
) -> Result<DreamDecisionResult, String> {
    ctx.operator_only(WHY_DECIDE)?;
    let s = state.clone();
    tokio::task::spawn_blocking(move || {
        let ran = run(&s, &id, agentmux_common::time::now_ms());
        let mut answer = decision(&s, &id, ran)?;
        then(&s, &mut answer)?;
        Ok(answer)
    })
    .await
    .map_err(|e| format!("agent:memory:dream: {e}"))?
}

async fn dream_reject(state: &AppState, ctx: &RpcContext, cmd: CommandDreamRejectData) -> Result<DreamDecisionResult, String> {
    ctx.operator_only(WHY_DECIDE)?;
    let s = state.clone();
    tokio::task::spawn_blocking(move || {
        let ran = dream_reject_impl(&s, &cmd.id, trigger::PERSON, agentmux_common::time::now_ms()).map(|()| Ran::Done { steps: 0 });
        decision(&s, &cmd.id, ran)
    })
    .await
    .map_err(|e| format!("agent:memory:dream_reject: {e}"))?
}

/// Queue a dream of one agent's memory (the pass itself runs in the loop).
fn dream_now(state: &AppState, ctx: &RpcContext, cmd: CommandDreamNowData) -> Result<DreamNowResult, String> {
    ctx.operator_only(WHY_DECIDE)?;
    dream_run::dream_now(state, &cmd.agent_id, agentmux_common::time::now_ms()).map(|id| DreamNowResult { id })
}

/// What "All agents" would do now.
async fn dream_all_plan(state: &AppState, ctx: &RpcContext) -> Result<DreamAllPlan, String> {
    ctx.operator_only(WHY_DECIDE)?;
    let state = state.clone();
    tokio::task::spawn_blocking(move || all_agents::plan(&state, agentmux_common::time::now_ms()))
        .await
        .map_err(|e| format!("agent:memory:dream_all_plan: {e}"))?
}

/// Queue a dream for every agent that has something new (the passes run in the loop).
async fn dream_all(state: &AppState, ctx: &RpcContext) -> Result<DreamAllResult, String> {
    ctx.operator_only(WHY_DECIDE)?;
    let state = state.clone();
    tokio::task::spawn_blocking(move || all_agents::queue_all(&state, "person", agentmux_common::time::now_ms()))
        .await
        .map_err(|e| format!("agent:memory:dream_all: {e}"))?
        .map(|count| DreamAllResult { count })
}

/// Stop the passes of the last "All agents" that have not started.
async fn dream_all_stop(state: &AppState, ctx: &RpcContext) -> Result<DreamAllResult, String> {
    ctx.operator_only(WHY_DECIDE)?;
    let state = state.clone();
    tokio::task::spawn_blocking(move || all_agents::stop_all(&state, agentmux_common::time::now_ms()))
        .await
        .map_err(|e| format!("agent:memory:dream_all_stop: {e}"))?
        .map(|count| DreamAllResult { count })
}

/// "Dream now" for all agents: what it would do, starting it, and stopping it.
fn register_dream_all(engine: &Arc<WshRpcEngine>, state: &AppState) {
    let s = state.clone();
    engine.register_typed(COMMAND_DREAM_ALL_PLAN, move |_cmd: CommandDreamAllPlanData, ctx| {
        let s = s.clone();
        async move { dream_all_plan(&s, &ctx).await }
    });
    let s = state.clone();
    engine.register_typed(COMMAND_DREAM_ALL, move |_cmd: CommandDreamAllData, ctx| {
        let s = s.clone();
        async move { dream_all(&s, &ctx).await }
    });
    let s = state.clone();
    engine.register_typed(COMMAND_DREAM_ALL_STOP, move |_cmd: CommandDreamAllStopData, ctx| {
        let s = s.clone();
        async move { dream_all_stop(&s, &ctx).await }
    });
}

pub fn register(engine: &Arc<WshRpcEngine>, state: &AppState) {
    // A dream recorded or moved to another state tells the window, so the status bar's count is not polled.
    let s = state.clone();
    state.id_store.set_dream_observer(Arc::new(move || {
        s.broker.publish_event::<crate::backend::mps_events::DreamsChanged>(&(), vec![], 0);
    }));
    dream_run::start_loop(state);
    // The loop of retiring lost agents starts beside it: both are the background care of the roster and its memory.
    super::app_api::agent_retire::start_loop(state);
    register_dream_all(engine, state);
    let s = state.clone();
    engine.register_typed(COMMAND_DREAMS_LIST, move |cmd: CommandDreamsListData, ctx| {
        let s = s.clone();
        async move { dreams_list(&s, &ctx, cmd) }
    });
    let s = state.clone();
    engine.register_typed(COMMAND_DREAMS_METRICS, move |cmd: CommandDreamsMetricsData, ctx| {
        let s = s.clone();
        async move { dreams_metrics(&s, &ctx, cmd).await }
    });
    let s = state.clone();
    engine.register_typed(COMMAND_POLLINATION, move |cmd: CommandPollinationData, ctx| {
        let s = s.clone();
        async move { pollination(&s, &ctx, cmd) }
    });
    let s = state.clone();
    engine.register_typed(COMMAND_DREAM_GROUPS, move |cmd: CommandDreamGroupsData, ctx| {
        let s = s.clone();
        async move { dream_groups(&s, &ctx, cmd).await }
    });
    let s = state.clone();
    engine.register_typed(COMMAND_HISTORY_LAYER, move |cmd: CommandHistoryLayerData, ctx| {
        let s = s.clone();
        async move { history_layer(&s, &ctx, cmd) }
    });
    let s = state.clone();
    engine.register_typed(COMMAND_HISTORY_UNDO_PASS, move |cmd: CommandHistoryUndoPassData, ctx| {
        let s = s.clone();
        async move { history_undo_pass(&s, &ctx, cmd) }
    });
    let s = state.clone();
    engine.register_typed(COMMAND_DREAM_GET, move |cmd: CommandDreamGetData, ctx| {
        let s = s.clone();
        async move { dream_get(&s, &ctx, cmd) }
    });
    let s = state.clone();
    engine.register_typed(COMMAND_DREAM_NOW, move |cmd: CommandDreamNowData, ctx| {
        let s = s.clone();
        async move { dream_now(&s, &ctx, cmd) }
    });
    let s = state.clone();
    engine.register_typed(COMMAND_DREAM_APPLY, move |cmd: CommandDreamApplyData, ctx| {
        let s = s.clone();
        async move {
            match cmd.op_id {
                Some(op) => decide_op(&s, &ctx, cmd.id.clone(), move |st, id, now| dream_apply_op_impl(st, id, &op, trigger::PERSON, now), |_, _| Ok(())).await,
                None => decide(&s, &ctx, cmd.id, dream_apply_impl).await,
            }
        }
    });
    let s = state.clone();
    engine.register_typed(COMMAND_DREAM_REJECT, move |cmd: CommandDreamRejectData, ctx| {
        let s = s.clone();
        async move { dream_reject(&s, &ctx, cmd).await }
    });
    let s = state.clone();
    engine.register_typed(COMMAND_DREAM_REVERT, move |cmd: CommandDreamRevertData, ctx| {
        let s = s.clone();
        async move {
            match cmd.op_id {
                Some(op) => {
                    let restore = cmd.restore.unwrap_or(false);
                    let (dream, undone) = (cmd.id.clone(), op.clone());
                    // An undo a later edit stopped offers a restore: say what it would write over, file by file.
                    let preview = move |st: &AppState, r: &mut DreamDecisionResult| -> Result<(), String> {
                        if !restore && !r.stale.is_empty() {
                            r.restore_plan = restore_preview(st, &dream, &undone)?;
                        }
                        Ok(())
                    };
                    decide_op(&s, &ctx, cmd.id.clone(), move |st, id, now| dream_undo_op_impl(st, id, &op, restore, trigger::PERSON, now), preview).await
                }
                None => decide(&s, &ctx, cmd.id, dream_revert_impl).await,
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backend::storage::dreams::{memory_kind, op, trigger, Dream, DreamOp};
    use crate::backend::storage::history_layer::{kind, Entry};
    use crate::server::tests::test_state;

    fn put(state: &AppState, id: &str, agent: &str, at: i64) {
        state.id_store.dream_insert(&Dream::queued(id, memory_kind::PERSONAL, agent, trigger::NIGHTLY, at)).unwrap();
    }

    fn list(state: &AppState, cmd: CommandDreamsListData) -> Vec<String> {
        dreams_list(state, &RpcContext::operator_for_tests(), cmd).unwrap().dreams.into_iter().map(|d| d.id).collect()
    }

    /// An agent holds the instance auth key like everything else in its environment: it cannot read the record.
    #[tokio::test]
    async fn an_agent_or_an_unproven_connection_cannot_read_the_record() {
        let state = test_state();
        put(&state, "d1", "a", 1);
        let agent = RpcContext { agent_id: "worker".to_string(), operator_proven: true, ..Default::default() };
        for ctx in [agent, RpcContext::default()] {
            let e = dreams_list(&state, &ctx, CommandDreamsListData::default()).unwrap_err();
            assert!(e.starts_with("FORBIDDEN"), "{e}");
            let e = dream_get(&state, &ctx, CommandDreamGetData { id: "d1".into() }).unwrap_err();
            assert!(e.starts_with("FORBIDDEN"), "{e}");
        }
    }

    /// Undo is the one write of the history layer: only the window may do it, and only for a real agent.
    #[tokio::test]
    async fn only_the_window_may_undo_a_history_pass() {
        let state = test_state();
        let mut agent = crate::backend::storage::agents::test_agent_def("a", "Agent", "claude", "agent", 1, "");
        state.mstore.agent_def_insert(&mut agent).unwrap();
        let mut tpl = crate::backend::storage::agents::test_agent_def("tpl", "Template", "claude", "agent", 1, "");
        tpl.is_seeded = 1;
        state.mstore.agent_def_insert(&mut tpl).unwrap();
        let put_entry = |id: &str, pass: &str, at: i64| {
            state.id_store.history_entry_put(&Entry {
                agent_id: "a".into(),
                id: id.into(),
                topic_id: "t1".into(),
                kind: kind::FACT.into(),
                text: format!("written by {pass}"),
                session_id: "s1".into(),
                first_pos: 0,
                last_pos: 0,
                quote: "word for word".into(),
                pass_id: pass.into(),
                created_at_ms: at,
                ..Default::default()
            }).unwrap();
        };
        put_entry("e1", "p1", 1);
        put_entry("e1", "p2", 2);
        put_entry("e2", "p2", 3);

        let cmd = CommandHistoryUndoPassData { agent_id: "a".into(), pass_id: "p2".into() };
        for ctx in [
            RpcContext { agent_id: "a".into(), operator_proven: true, ..Default::default() },
            RpcContext::default(),
        ] {
            let e = history_undo_pass(&state, &ctx, cmd.clone()).unwrap_err();
            assert!(e.starts_with("FORBIDDEN"), "{e}");
        }
        assert_eq!(history_undo_pass(&state, &RpcContext::operator_for_tests(), cmd.clone()).unwrap().undone, 2);
        assert_eq!(state.id_store.history_entries("a", None).unwrap().len(), 1);
        assert_eq!(history_undo_pass(&state, &RpcContext::operator_for_tests(), cmd).unwrap().undone, 0, "undoing twice changes nothing");
        let e = history_undo_pass(&state, &RpcContext::operator_for_tests(), CommandHistoryUndoPassData { agent_id: "tpl".into(), pass_id: "p1".into() }).unwrap_err();
        assert!(e.contains("template"), "{e}");
        let e = history_undo_pass(&state, &RpcContext::operator_for_tests(), CommandHistoryUndoPassData { agent_id: "nobody".into(), pass_id: "p1".into() }).unwrap_err();
        assert!(e.contains("no agent"), "{e}");
    }

    #[tokio::test]
    async fn the_window_pages_through_the_list_newest_first_and_narrows_it() {
        let state = test_state();
        for (id, agent, at) in [("d1", "a", 5), ("d2", "b", 5), ("d3", "a", 5), ("d4", "a", 9)] {
            put(&state, id, agent, at);
        }
        assert_eq!(list(&state, CommandDreamsListData::default()), ["d4", "d3", "d2", "d1"]);
        let page = |before_id: &str| CommandDreamsListData {
            limit: Some(2),
            before_ms: Some(5),
            before_id: Some(before_id.into()),
            ..Default::default()
        };
        assert_eq!(list(&state, CommandDreamsListData { limit: Some(2), ..Default::default() }), ["d4", "d3"]);
        assert_eq!(list(&state, page("d3")), ["d2", "d1"], "same-millisecond dreams are not skipped");
        assert_eq!(list(&state, CommandDreamsListData { agent_id: Some("a".into()), ..Default::default() }), ["d4", "d3", "d1"]);
    }

    #[tokio::test]
    async fn a_cursor_needs_both_halves() {
        let e = dreams_list(&test_state(), &RpcContext::operator_for_tests(), CommandDreamsListData { before_ms: Some(1), ..Default::default() })
            .unwrap_err();
        assert!(e.contains("come together"), "{e}");
    }

    #[tokio::test]
    async fn an_opened_dream_carries_its_operations_in_order() {
        let state = test_state();
        put(&state, "d1", "a", 1);
        let mk = |id: &str, file: &str| DreamOp {
            id: id.into(),
            dream_id: String::new(),
            seq: 0,
            op: op::REWRITE.into(),
            filename: file.into(),
            merged_from: "[]".into(),
            base_hash: "h".into(),
            base_text: "old".into(),
            new_text: "new".into(),
            reason: "stale".into(),
            evidence: "[]".into(),
            flags: "[]".into(),
            applied_version_id: String::new(),
            merged_bases: "[]".into(),
        };
        state.id_store.dream_ops_insert("d1", &[mk("o1", "b.md"), mk("o2", "a.md")]).unwrap();
        let got = dream_get(&state, &RpcContext::operator_for_tests(), CommandDreamGetData { id: "d1".into() }).unwrap();
        assert_eq!(got.dream.id, "d1");
        assert_eq!(got.ops.iter().map(|o| (o.id.as_str(), o.seq, o.filename.as_str())).collect::<Vec<_>>(), [("o1", 0, "b.md"), ("o2", 1, "a.md")]);
        assert_eq!((got.ops[0].base_text.as_str(), got.ops[0].new_text.as_str()), ("old", "new"));
        // With no second check srv marks its own line approved: the person is not told a check ran.
        use crate::backend::storage::dreams::OpCheck;
        state.id_store.dream_checks_insert("d1", &[OpCheck::approved("o1", "[]", ""), OpCheck::approved("o2", "[]", "m")]).unwrap();
        let got = dream_get(&state, &RpcContext::operator_for_tests(), CommandDreamGetData { id: "d1".into() }).unwrap();
        assert_eq!((got.ops[0].check.as_str(), got.ops[1].check.as_str()), ("", "approved"));
        let e = dream_get(&state, &RpcContext::operator_for_tests(), CommandDreamGetData { id: "nope".into() }).unwrap_err();
        assert!(e.starts_with("not-found"), "{e}");
    }

    /// An agent holds the instance auth key like everything else in its environment: it cannot decide about a dream.
    #[tokio::test]
    async fn an_agent_or_an_unproven_connection_cannot_decide() {
        let state = test_state();
        put(&state, "d1", "a", 1);
        let agent = RpcContext { agent_id: "worker".to_string(), operator_proven: true, ..Default::default() };
        for ctx in [agent, RpcContext::default()] {
            let e = decide(&state, &ctx, "d1".into(), dream_apply_impl).await.unwrap_err();
            assert!(e.starts_with("FORBIDDEN"), "{e}");
            let e = decide(&state, &ctx, "d1".into(), dream_revert_impl).await.unwrap_err();
            assert!(e.starts_with("FORBIDDEN"), "{e}");
            let e = dream_reject(&state, &ctx, CommandDreamRejectData { id: "d1".into() }).await.unwrap_err();
            assert!(e.starts_with("FORBIDDEN"), "{e}");
        }
    }

    #[tokio::test]
    async fn only_the_person_can_ask_for_a_dream_now() {
        let state = test_state();
        let agent = RpcContext { agent_id: "worker".to_string(), operator_proven: true, ..Default::default() };
        for ctx in [agent, RpcContext::default()] {
            let e = dream_now(&state, &ctx, CommandDreamNowData { agent_id: "a".into() }).unwrap_err();
            assert!(e.starts_with("FORBIDDEN"), "{e}");
        }
        let e = dream_now(&state, &RpcContext::operator_for_tests(), CommandDreamNowData { agent_id: "nobody".into() }).unwrap_err();
        assert!(e.contains("no agent"), "{e}");
    }

    #[tokio::test]
    async fn the_person_rejects_a_ready_dream_and_the_record_says_who() {
        use crate::backend::storage::dreams::state as dstate;
        let state = test_state();
        put(&state, "d1", "a", 1);
        for (from, to) in [(dstate::QUEUED, dstate::RUNNING), (dstate::RUNNING, dstate::READY)] {
            assert!(state.id_store.dream_move("d1", from, to, "", "", 2).unwrap());
        }
        let got = dream_reject(&state, &RpcContext::operator_for_tests(), CommandDreamRejectData { id: "d1".into() }).await.unwrap();
        assert_eq!(got, DreamDecisionResult { state: dstate::REJECTED.into(), steps: 0, stale: vec![], restore_plan: vec![] });
        let d = state.id_store.dream_get("d1").unwrap().unwrap();
        assert_eq!((d.state.as_str(), d.decided_by.as_str()), (dstate::REJECTED, trigger::PERSON));
    }

    #[tokio::test]
    async fn a_dream_that_is_not_ready_is_not_applied_and_an_unknown_one_is_not_found() {
        let state = test_state();
        put(&state, "d1", "a", 1);
        let ctx = RpcContext::operator_for_tests();
        let e = decide(&state, &ctx, "d1".into(), dream_apply_impl).await.unwrap_err();
        assert!(e.contains("not ready"), "{e}");
        let e = decide(&state, &ctx, "nope".into(), dream_revert_impl).await.unwrap_err();
        assert!(e.contains("not found"), "{e}");
    }
}
