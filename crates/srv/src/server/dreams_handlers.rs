// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! `agent:memory:dreams_list` and `agent:memory:dream_get`: the Dreams record, read by the Memory pane
//! (docs/specs/SPEC_DREAMS_BACKGROUND_MEMORY_ORGANIZING_2026_11_27.md §9).
//!
//! Both are **window-only**, like adopting memory: an opened dream holds quotes from the agent's sessions and the text of
//! memory files, which is the person's to read and not another agent's.

use std::sync::Arc;

use crate::backend::rpc::engine::WshRpcEngine;
use crate::backend::rpc_types::{
    CommandDreamGetData, CommandDreamsListData, DreamGetResult, DreamsListResult, RpcContext, COMMAND_DREAMS_LIST,
    COMMAND_DREAM_GET,
};

use super::AppState;

const WHY: &str = "only the person reads the record of Dreams, in the Memory pane";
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
    Ok(DreamsListResult { dreams: dreams.into_iter().map(Into::into).collect() })
}

fn dream_get(state: &AppState, ctx: &RpcContext, cmd: CommandDreamGetData) -> Result<DreamGetResult, String> {
    ctx.operator_only(WHY)?;
    let dream = state
        .id_store
        .dream_get(&cmd.id)
        .map_err(|e| format!("agent:memory:dream_get: {e}"))?
        .ok_or_else(|| format!("not-found: no dream {}", cmd.id))?;
    let ops = state.id_store.dream_ops(&cmd.id).map_err(|e| format!("agent:memory:dream_get: {e}"))?;
    Ok(DreamGetResult { dream: dream.into(), ops: ops.into_iter().map(Into::into).collect() })
}

pub fn register(engine: &Arc<WshRpcEngine>, state: &AppState) {
    let s = state.clone();
    engine.register_typed(COMMAND_DREAMS_LIST, move |cmd: CommandDreamsListData, ctx| {
        let s = s.clone();
        async move { dreams_list(&s, &ctx, cmd) }
    });
    let s = state.clone();
    engine.register_typed(COMMAND_DREAM_GET, move |cmd: CommandDreamGetData, ctx| {
        let s = s.clone();
        async move { dream_get(&s, &ctx, cmd) }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backend::storage::dreams::{memory_kind, op, trigger, Dream, DreamOp};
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
        let e = dream_get(&state, &RpcContext::operator_for_tests(), CommandDreamGetData { id: "nope".into() }).unwrap_err();
        assert!(e.starts_with("not-found"), "{e}");
    }
}
