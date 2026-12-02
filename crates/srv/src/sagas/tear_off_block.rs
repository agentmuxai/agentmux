// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// Phase E.5.5 — TearOffBlock saga.
//
// Migrates the reducer-state portion of `wcore::tear_off_block` to
// a reducer-driven multi-step. The original wcore function does
// substantial layout work (rebuilds the new tab's `LayoutState`
// rootnode, queues a layout-delete action on the source
// tab's pendingbackendactions) — that's E.4 territory and stays
// wcore-direct in the RPC handler that wraps this saga. The
// reducer/SQLite portion is what fixes the smoke regression
// (the new workspace was invisible to the reducer because wcore
// bypassed it).
//
// **Steps:**
// 1. `CreateWorkspace { name: "" }`
// 2. `CreateTab { workspace_id: new_ws_id, name: "" }`
// 3. `MoveBlock { block_id, src=source_tab, dst=new_tab, dst_index: 0 }`
//    — then one more `MoveBlock` per other member when a whole pane (its
//    full tab stack) is torn off, in stack order, after the visible one so
//    that the new tab's `blockids[0]` is the visible block.
//
// Auto-close-source-tab and layout setup are NOT here — see the
// RPC handler in `service.rs` for those steps.
//
// **Compensation:**
// * Step 3 fails after step 1+2 → `DeleteWorkspace { new_ws_id }`
//   (cascades through tabs to blocks; no blocks landed in the new
//   tab at this point). When the failing move is not the first, the
//   members already moved go back to the source tab first, or the
//   cascade would delete them.
// * Step 2 fails after step 1 → `DeleteWorkspace { new_ws_id }`.
// * Step 1 fails → nothing to compensate.

use agentmux_common::ipc::{Command, Event};
use serde_json::{json, Value};

use super::{
    alloc_saga_id, classify_run_saga_result, emit_saga_started, emit_terminal, run_saga, SagaCtx,
};
use crate::server::AppState;

/// Run the TearOffBlock saga for ONE block. On success, returns
/// `{"new_workspace_id": "...", "new_tab_id": "..."}`.
pub async fn run(
    state: &AppState,
    block_id: String,
    source_tab_id: String,
    source_workspace_id: String,
) -> Result<Value, String> {
    run_stack(state, block_id, Vec::new(), source_tab_id, source_workspace_id).await
}

/// The blocks a tear-off moves, in the order they move: `block_id` (the
/// visible tab) first, then the other `members` in their given order. Empty
/// or without `block_id` in it, `members` means just `block_id`; repeats are
/// dropped.
pub(crate) fn tear_off_order(block_id: &str, members: &[String]) -> Vec<String> {
    let mut order = vec![block_id.to_string()];
    if members.iter().any(|m| m == block_id) {
        for m in members {
            if !order.contains(m) {
                order.push(m.clone());
            }
        }
    }
    order
}

/// Run the TearOffBlock saga for a whole pane: `members` is its tab stack in
/// order, `block_id` the visible one (see [`tear_off_order`]). Same return
/// value as [`run`].
pub async fn run_stack(
    state: &AppState,
    block_id: String,
    members: Vec<String>,
    source_tab_id: String,
    source_workspace_id: String,
) -> Result<Value, String> {
    let order = tear_off_order(&block_id, &members);
    // Pre-condition: block exists and belongs to source_tab; source
    // tab is in source_workspace. Reducer would catch the structural
    // mismatch via MoveBlock validation, but check up-front so we
    // don't allocate a workspace + tab and then have to compensate.
    {
        let s = state.srv_state.lock().await;
        // R3 diagnostic (#1681): a tear-off that references a workspace/tab/block
        // this srv never created points at a frontend↔backend desync (a window
        // bootstrapped a workspace that was never persisted), NOT a simple
        // structural mismatch. The pre-condition used to reject SILENTLY (no log
        // line — only an http-perf 0.05ms blip), which is why the 2nd-window
        // tear-off failure was so hard to attribute. Log the full state context
        // at ERROR on every rejection so a single repro is conclusive: does the
        // source workspace exist in srv at all?
        let reject = |reason: &str, s: &crate::state::State| {
            tracing::error!(
                target: "dnd:svc",
                reason = %reason,
                block_id = %block_id,
                source_tab_id = %source_tab_id,
                source_workspace_id = %source_workspace_id,
                source_ws_exists = s.workspaces.contains_key(&source_workspace_id),
                source_tab_exists = s.tabs.contains_key(&source_tab_id),
                block_exists = s.blocks.contains_key(&block_id),
                known_workspaces = s.workspaces.len(),
                known_tabs = s.tabs.len(),
                known_blocks = s.blocks.len(),
                "[dnd:svc] TearOffBlock REJECTED — possible frontend/backend workspace desync"
            );
        };
        for member in &order {
            match s.blocks.get(member) {
                None => {
                    reject("block_not_found", &s);
                    return Err(format!("TearOffBlock: block not found: {}", member));
                }
                Some(block) if block.tab_id != source_tab_id => {
                    reject("block_in_other_tab", &s);
                    return Err(format!(
                        "TearOffBlock: block {} is in tab {}, not {}",
                        member, block.tab_id, source_tab_id
                    ));
                }
                _ => {}
            }
        }
        match s.tabs.get(&source_tab_id) {
            None => {
                reject("source_tab_not_found", &s);
                return Err(format!(
                    "TearOffBlock: source tab not found: {}",
                    source_tab_id
                ));
            }
            Some(tab) if tab.workspace_id != source_workspace_id => {
                reject("tab_in_other_workspace", &s);
                return Err(format!(
                    "TearOffBlock: tab {} is in workspace {}, not {}",
                    source_tab_id, tab.workspace_id, source_workspace_id
                ));
            }
            _ => {}
        }
    }

    let saga_id = alloc_saga_id(state);
    if let Err(e) = emit_saga_started(
        state,
        saga_id,
        "tear_off_block",
        serde_json::json!({
            "block_id": &block_id,
            "members": &order,
            "source_tab_id": &source_tab_id,
        }),
    )
    .await
    {
        return Err(e);
    }
    let ctx = SagaCtx::new(state, saga_id);
    let result = run_saga("tear_off_block", run_inner(ctx, order, source_tab_id)).await;
    emit_terminal(state, saga_id, classify_run_saga_result(&result)).await;
    result
}

/// Mark `workspace_id` as a floating window's: a floating window has no pin band, so a pane of it is not pinnable, and
/// the opener registry only knows the windows an agent opened. A failure deletes the workspace again.
async fn mark_floating(ctx: &SagaCtx<'_>, workspace_id: &str) -> Result<(), String> {
    let patch = serde_json::json!({ crate::server::service::pin::FLOATING_WORKSPACE_META: true });
    if let Err(reason) = ctx.dispatch(Command::UpdateWorkspaceMeta { workspace_id: workspace_id.to_string(), meta_patch: patch }).await {
        ctx.compensate(Command::DeleteWorkspace { workspace_id: workspace_id.to_string(), force: false }).await;
        return Err(reason);
    }
    Ok(())
}

async fn run_inner(
    ctx: SagaCtx<'_>,
    order: Vec<String>,
    source_tab_id: String,
) -> Result<Value, String> {
    // Step 1: new workspace.
    let create_ws_events = ctx
        .dispatch(Command::CreateWorkspace {
            name: String::new(),
        })
        .await
        .map_err(|e| format!("TearOffBlock step 1 (CreateWorkspace): {}", e))?;
    let new_workspace_id = create_ws_events
        .iter()
        .find_map(|e| match e {
            Event::WorkspaceCreated { workspace_id, .. } => Some(workspace_id.clone()),
            _ => None,
        })
        .ok_or_else(|| {
            "TearOffBlock: CreateWorkspace did not emit WorkspaceCreated".to_string()
        })?;
    // Step 1b: say the workspace is a floating window's (a pane in it is not pinnable).
    if let Err(reason) = mark_floating(&ctx, &new_workspace_id).await {
        return Err(format!("TearOffBlock step 1b (floating mark): {}", reason));
    }

    // Step 2: new tab in the new workspace.
    let create_tab_events = match ctx
        .dispatch(Command::CreateTab {
            workspace_id: new_workspace_id.clone(),
            name: String::new(),
        })
        .await
    {
        Ok(evs) => evs,
        Err(reason) => {
            // `force: false` — internal compensation (Step 5 PR 2).
            ctx.compensate(Command::DeleteWorkspace {
                workspace_id: new_workspace_id.clone(),
                force: false,
            })
            .await;
            return Err(format!("TearOffBlock step 2 (CreateTab): {}", reason));
        }
    };
    let new_tab_id = create_tab_events
        .iter()
        .find_map(|e| match e {
            Event::TabCreated { tab_id, .. } => Some(tab_id.clone()),
            _ => None,
        })
        .ok_or_else(|| {
            "TearOffBlock: CreateTab did not emit TabCreated".to_string()
        })?;

    // Step 3: move the blocks, the visible one first (so it is the new tab's
    // `blockids[0]`), the rest after it in stack order.
    for (i, member) in order.iter().enumerate() {
        if let Err(reason) = ctx
            .dispatch(Command::MoveBlock {
                block_id: member.clone(),
                src_tab_id: source_tab_id.clone(),
                dst_tab_id: new_tab_id.clone(),
                dst_index: i as u32,
            })
            .await
        {
            // Put the members that already moved back where they were, or
            // deleting the workspace would delete them with it.
            for moved in order[..i].iter().rev() {
                ctx.compensate(Command::MoveBlock {
                    block_id: moved.clone(),
                    src_tab_id: new_tab_id.clone(),
                    dst_tab_id: source_tab_id.clone(),
                    dst_index: u32::MAX,
                })
                .await;
            }
            // Compensate: delete the workspace (cascades the empty tab).
            // `force: false` — internal compensation (Step 5 PR 2).
            ctx.compensate(Command::DeleteWorkspace {
                workspace_id: new_workspace_id.clone(),
                force: false,
            })
            .await;
            return Err(format!("TearOffBlock step 3 (MoveBlock {}): {}", member, reason));
        }
    }

    Ok(json!({
        "new_workspace_id": new_workspace_id,
        "new_tab_id": new_tab_id,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backend::obj::{Block, Tab};
    use crate::server::tests::{dispatch_apply, test_state};

    #[tokio::test]
    async fn happy_path_creates_workspace_tab_and_moves_block() {
        let state = test_state();
        // Seed: workspace with one tab containing a block.
        let ws_evs = dispatch_apply(
            &state,
            agentmux_common::ipc::Command::CreateWorkspace { name: "src".into() },
        )
        .await;
        let ws_id = ws_evs
            .iter()
            .find_map(|e| match e {
                Event::WorkspaceCreated { workspace_id, .. } => Some(workspace_id.clone()),
                _ => None,
            })
            .unwrap();
        let tab_evs = dispatch_apply(
            &state,
            agentmux_common::ipc::Command::CreateTab {
                workspace_id: ws_id.clone(),
                name: "t".into(),
            },
        )
        .await;
        let tab_id = tab_evs
            .iter()
            .find_map(|e| match e {
                Event::TabCreated { tab_id, .. } => Some(tab_id.clone()),
                _ => None,
            })
            .unwrap();
        let blk_evs = dispatch_apply(
            &state,
            agentmux_common::ipc::Command::CreateBlock {
                tab_id: tab_id.clone(),
                meta: serde_json::Value::Null,
            },
        )
        .await;
        let block_id = blk_evs
            .iter()
            .find_map(|e| match e {
                Event::BlockCreated { block_id, .. } => Some(block_id.clone()),
                _ => None,
            })
            .unwrap();

        let result = run(&state, block_id.clone(), tab_id.clone(), ws_id.clone())
            .await
            .unwrap();
        let new_ws_id = result["new_workspace_id"].as_str().unwrap();
        let new_tab_id = result["new_tab_id"].as_str().unwrap();

        // Reducer: source tab has no blocks; new tab has the block.
        let s = state.srv_state.lock().await;
        assert!(s.tabs[&tab_id].block_ids.is_empty());
        assert_eq!(
            s.tabs[new_tab_id].block_ids,
            vec![block_id.clone()],
            "block should be in new tab"
        );
        assert_eq!(s.blocks[&block_id].tab_id, new_tab_id);
        assert_eq!(s.workspaces[new_ws_id].tab_ids, vec![new_tab_id.to_string()]);

        // SQLite: matches.
        drop(s);
        let new_tab = state.mstore.get::<Tab>(new_tab_id).unwrap().unwrap();
        assert_eq!(new_tab.blockids, vec![block_id.clone()]);
        let block = state.mstore.get::<Block>(&block_id).unwrap().unwrap();
        assert_eq!(block.parentoref, format!("tab:{}", new_tab_id));
        // The new workspace is marked as a floating window's.
        let new_ws = state.mstore.get::<crate::backend::obj::Workspace>(new_ws_id).unwrap().unwrap();
        assert_eq!(new_ws.meta.get(crate::server::service::pin::FLOATING_WORKSPACE_META), Some(&serde_json::json!(true)));
    }

    #[tokio::test]
    async fn rejects_when_block_not_in_source_tab() {
        let state = test_state();
        let ws_evs = dispatch_apply(
            &state,
            agentmux_common::ipc::Command::CreateWorkspace { name: "w".into() },
        )
        .await;
        let ws_id = ws_evs
            .iter()
            .find_map(|e| match e {
                Event::WorkspaceCreated { workspace_id, .. } => Some(workspace_id.clone()),
                _ => None,
            })
            .unwrap();
        let _ = dispatch_apply(
            &state,
            agentmux_common::ipc::Command::CreateTab {
                workspace_id: ws_id.clone(),
                name: "t".into(),
            },
        )
        .await;
        let err = run(
            &state,
            "ghost-block".into(),
            "ghost-tab".into(),
            ws_id,
        )
        .await
        .unwrap_err();
        assert!(err.contains("block not found") || err.contains("source tab not found"), "got: {}", err);
    }
}
