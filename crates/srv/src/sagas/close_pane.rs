// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// ClosePane saga — closes every block in a pane, each one stopped before its
// records are deleted. docs/specs/SPEC_AGENT_PANE_CLOSE_GRACEFUL_SHUTDOWN_2026_09_18.md
//
// A pane (layout leaf) can hold several blocks as tabs (`block_stack`). The
// pane's × used to send one `DeleteBlock` for the visible tab only, leaving
// every other tab's agent running with no pane (§2 of the spec), and the
// `ClosePane` MCP tool had the same gap (#3202). This saga takes the whole set.
//
// **Steps (§4.2, §9.2):**
// 1. `agent_teardown::run_many(.., Policy::close())` over every block at
//    once, one deadline (SPEC_AGENT_TEARDOWN_SINGLE_PATH_2026_10_01.md): refuse
//    respawn and messaging delivery, interrupt any turn, let the process
//    exit (force-kill at the deadline), THEN drop its process tracker, then
//    save final state (`session:active_pid` cleared, instance row `stopped`
//    + `ended_at`) while the block record still exists.
// 2. `DeleteBlock { tab_id, block_id }` through the reducer, per block.
//
// **Then, once for the pane:** if every member of the leaf is gone, delete
// the leaf (`LayoutDeleteNode`) and queue one frontend `delete` for it.
// A leaf that still has a live member keeps its pane: closing one tab of a
// stack must never take its siblings with it. Just the closed tabs leave
// srv's tree (`LayoutDeleteNodeByBlock`), whichever frontend flow closed them.
//
// **Compensation:** none, same as `delete_block` — a stopped process and a
// deleted record cannot be recreated from saga state. A block whose
// `DeleteBlock` dispatch fails stays in the tab with its process stopped;
// closing it again finishes the job.
//
// **Cut off** by the end of srv: the next start finishes it (`cut_off_close`), from what the saga's first row says.

use agentmux_common::ipc::Command;
use serde_json::{json, Value};

use super::{
    alloc_saga_id, classify_run_saga_result, emit_saga_started, emit_terminal, run_saga, SagaCtx,
};
use crate::backend::blockcontroller;
use crate::server::AppState;

/// Close `block_ids` (normally every member of one pane's stack). Ids that no
/// longer exist are skipped; ids in different tabs are rejected. On success
/// returns `{"tab_id": "...", "block_ids": [...closed...], "leaf_removed": bool}`.
pub async fn run(state: &AppState, block_ids: Vec<String>) -> Result<Value, String> {
    run_with(state, block_ids, CloseOpts::default()).await
}

/// How the caller's frontend handles the layout.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CloseOpts {
    /// The frontend kept the pane on screen (showing the shutdown log,
    /// SPEC_AGENT_SELF_QUIT_2026_09_24.md §5.5) instead of removing it first,
    /// so srv must queue a frontend `delete` for EVERY closed member — the
    /// frontend removes each as it arrives, the last one taking the pane.
    /// `false` (the historical flow): the frontend already removed what it
    /// closed, and one `delete` for the visible block covers a whole leaf.
    pub frontend_waits: bool,
    /// Park the agents' blocks whatever `agents:always_available` says: the explicit detach
    /// (`Agents detach`), where the setting only decides what a plain close does.
    pub park_agents: bool,
}

pub async fn run_with(state: &AppState, block_ids: Vec<String>, opts: CloseOpts) -> Result<Value, String> {
    let mut ids: Vec<String> = Vec::new();
    for id in block_ids {
        if !id.is_empty() && !ids.contains(&id) {
            ids.push(id);
        }
    }
    if ids.is_empty() {
        return Err("ClosePane: no block ids".to_string());
    }

    let (tab_id, present, leaf_to_delete) = {
        let s = state.srv_state.lock().await;
        let mut tab_id: Option<String> = None;
        let mut present = Vec::new();
        for id in &ids {
            let Some(block) = s.blocks.get(id) else {
                continue; // already gone
            };
            match &tab_id {
                None => tab_id = Some(block.tab_id.clone()),
                Some(t) if *t != block.tab_id => {
                    return Err(format!(
                        "ClosePane: blocks span tabs ({} is in {}, not {})",
                        id, block.tab_id, t
                    ));
                }
                Some(_) => {}
            }
            present.push(id.clone());
        }
        let Some(tab_id) = tab_id else {
            return Err(format!("ClosePane: block not found: {}", ids.join(", ")));
        };
        if !s.tabs.contains_key(&tab_id) {
            return Err(format!("ClosePane: tab not found: {}", tab_id));
        }
        // The leaf to remove: the one holding these blocks, and only if none
        // of its members survives this close.
        let leaf_to_delete = s
            .tabs
            .get(&tab_id)
            .and_then(|t| t.rootnode.as_ref())
            .and_then(|root| {
                present
                    .iter()
                    .find_map(|id| crate::backend::layout::find_leaf_containing_block(root, id))
            })
            .and_then(|leaf| {
                let data = leaf.data.as_ref()?;
                let all_closing = crate::backend::layout::leaf_members(data)
                    .iter()
                    .all(|m| ids.contains(m) || !s.blocks.contains_key(m));
                all_closing.then(|| (leaf.id.clone(), data.block_id.clone()))
            });
        (tab_id, present, leaf_to_delete)
    };

    let saga_id = alloc_saga_id(state);
    emit_saga_started(
        state,
        saga_id,
        "close_pane",
        json!({
            "tab_id": &tab_id,
            "block_ids": &present,
            "park_agents": opts.park_agents,
        }),
    )
    .await?;
    let ctx = SagaCtx::new(state, saga_id);
    let result = run_saga(
        "close_pane",
        run_inner(ctx, tab_id, present.clone(), leaf_to_delete, opts, gone_before(&ids, &present)),
    )
    .await;
    for id in &present {
        finish_close(state, id).await;
    }
    emit_terminal(state, saga_id, classify_run_saga_result(&result)).await;
    result
}

async fn run_inner(
    ctx: SagaCtx<'_>,
    tab_id: String,
    block_ids: Vec<String>,
    leaf_to_delete: Option<(String, String)>,
    opts: CloseOpts,
    // Asked for, but already gone before this close: a waiting frontend still
    // shows them, so they get a frontend `delete` too.
    gone: Vec<String>,
) -> Result<Value, String> {
    // An agent's block outlives its pane when `agents:always_available` is on: parked, not stopped
    // or deleted. Its pane leaves the layout below like any other member's.
    let parked = super::park_agents::park_agent_blocks(&ctx, &block_ids, opts.park_agents).await;
    // An explicit park never falls through to a stop and a delete: what could not be parked stays as it is.
    if opts.park_agents {
        let left = super::park_agents::not_parked(&block_ids, &parked);
        if !left.is_empty() {
            return Err(format!("ClosePane: could not park {}: it is left running and in its pane", left.join(", ")));
        }
    }
    let closing = super::park_agents::not_parked(&block_ids, &parked);
    super::agent_teardown::run_many(ctx.state, &closing, super::agent_teardown::Policy::close()).await;
    let failed = delete_members(&ctx, &tab_id, &closing).await;

    // A member whose delete failed still exists; removing the leaf now would
    // leave it in the tab with no pane — the orphan this saga exists to
    // prevent. Return before touching the layout (as `delete_block` does);
    // the pane stays, and closing it again finishes the job.
    if !failed.is_empty() {
        return Err(report_failed_close(ctx.state, &tab_id, &block_ids, &gone, &failed, opts.frontend_waits).await);
    }

    // The stop can take seconds. A view added to the pane meanwhile keeps the pane: without this it stayed in the tab with
    // no place on screen.
    let leaf_to_delete = match leaf_to_delete {
        Some((node_id, _)) if leaf_has_others(ctx.state, &tab_id, &node_id, &block_ids).await => None,
        unchanged => unchanged,
    };
    let leaf_removed = leaf_to_delete.is_some();
    // A kept pane loses just these tabs in srv's own tree too, before any
    // frontend is told: the frontend shows srv's stored tree whenever its own
    // differs (#4946), so a member left here came back as a "(No View)" tab.
    // Removing a member no pane holds any more (the frontend's own
    // `pane.removeTab` got there first) changes nothing.
    if !leaf_removed {
        delete_members_from_layout(&ctx, &tab_id, block_ids.iter().chain(gone.iter())).await;
    }
    // srv's tree loses the pane BEFORE any frontend is told to (what `delete_block` does too): the
    // frontend shows srv's stored tree whenever its own differs, and reads it at the moment the queued
    // action reaches it. Queued first, the row it read was the one with the pane still in it, and when
    // the row that followed didn't reach it, it showed the pane again with nothing behind it: an empty
    // spot in the layout, now and then, for as long as the tab stayed open. Queued after, every row
    // that holds the `delete` also holds the tree without the pane.
    if let Some((node_id, _)) = &leaf_to_delete {
        delete_leaf(&ctx, &tab_id, node_id).await;
    }
    tell_frontend(ctx.state, &tab_id, &block_ids, &gone, leaf_to_delete.as_ref(), opts.frontend_waits).await;

    Ok(json!({
        "tab_id": tab_id,
        "block_ids": block_ids,
        "leaf_removed": leaf_removed,
    }))
}

/// Whether the pane `node_id` of `tab_id` holds a live member besides `closing`.
async fn leaf_has_others(state: &AppState, tab_id: &str, node_id: &str, closing: &[String]) -> bool {
    let s = state.srv_state.lock().await;
    let leaf = s.tabs.get(tab_id).and_then(|t| t.rootnode.as_ref()).and_then(|root| crate::backend::layout::find_node_by_id(root, node_id));
    leaf.and_then(|l| l.data.as_ref())
        .is_some_and(|data| crate::backend::layout::leaf_members(data).iter().any(|m| !closing.contains(m) && s.blocks.contains_key(m)))
}

/// `DeleteBlock` for each block of `closing`. Returns the ones that failed, each with its reason.
async fn delete_members(ctx: &SagaCtx<'_>, tab_id: &str, closing: &[String]) -> Vec<(String, String)> {
    let mut failed = Vec::new();
    for block_id in closing {
        if let Err(reason) = ctx
            .dispatch(Command::DeleteBlock {
                tab_id: tab_id.to_string(),
                block_id: block_id.clone(),
            })
            .await
        {
            tracing::warn!(
                tab_id = %tab_id,
                block_id = %block_id,
                "[saga] ClosePane: DeleteBlock dispatch failed (process already stopped): {}",
                reason
            );
            failed.push((block_id.clone(), reason));
        }
    }
    failed
}

/// Some member's delete failed: tell a waiting frontend what did close, show the error on the ones
/// that did not, and return the saga's error.
async fn report_failed_close(
    state: &AppState,
    tab_id: &str,
    block_ids: &[String],
    gone: &[String],
    failed: &[(String, String)],
    frontend_waits: bool,
) -> String {
    // A waiting frontend still shows every member, including the ones
    // that DID close — tell it to drop those, or they'd stay on screen
    // with nothing behind them (ReAgent P1 on #3784). The failed ones stay
    // and show the error.
    if frontend_waits {
        let mut closed: Vec<String> =
            block_ids.iter().filter(|id| !failed.iter().any(|(f, _)| &f == id)).cloned().collect();
        closed.extend(gone.iter().cloned());
        queue_member_deletes(state, tab_id, &closed).await;
    }
    // Only the members that failed show the error; the ones that closed
    // are on their way out (ReAgent P2 on #3784).
    let reasons: Vec<String> = failed.iter().map(|(id, reason)| format!("{id}: {reason}")).collect();
    let reason = format!("ClosePane: {}", reasons.join("; "));
    for (id, _) in failed {
        publish_shutdown_error(state, id, &reason);
    }
    reason
}

/// Remove each block from srv's layout tree (best-effort: a failure is logged and the close goes on).
async fn delete_members_from_layout(ctx: &SagaCtx<'_>, tab_id: &str, block_ids: impl Iterator<Item = &String>) {
    for block_id in block_ids {
        if let Err(reason) = ctx
            .dispatch(Command::LayoutDeleteNodeByBlock {
                tab_id: tab_id.to_string(),
                block_id: block_id.clone(),
                correlation_id: String::new(),
            })
            .await
        {
            tracing::warn!(
                tab_id = %tab_id,
                block_id = %block_id,
                "[saga] ClosePane: LayoutDeleteNodeByBlock failed (best-effort): {}",
                reason
            );
        }
    }
}

/// Remove a pane's leaf from srv's tree. Best-effort, as in `delete_block`: the blocks are already gone.
async fn delete_leaf(ctx: &SagaCtx<'_>, tab_id: &str, node_id: &str) {
    if let Err(reason) = ctx
        .dispatch(Command::LayoutDeleteNode {
            tab_id: tab_id.to_string(),
            node_id: node_id.to_string(),
            correlation_id: String::new(),
        })
        .await
    {
        tracing::warn!(
            tab_id = %tab_id,
            node_id = %node_id,
            "[saga] ClosePane: LayoutDeleteNode failed (best-effort): {}",
            reason
        );
    }
}

/// Tell the window the pane is gone, after srv's own tree already lost it. A window that still shows
/// every member (`frontend_waits`, §5.5) gets one `delete` each, in one batch: its handler removes just
/// that member, and the last one removes the leaf. That is queued whether or not the leaf goes, since
/// closing one tab of a kept pane needs it just as much. Otherwise one `delete` for the pane, keyed on
/// its visible block, not one per member, which is what produced the "could not find leaf node with
/// blockId" errors when each member sent its own.
async fn tell_frontend(
    state: &AppState,
    tab_id: &str,
    block_ids: &[String],
    gone: &[String],
    leaf_to_delete: Option<&(String, String)>,
    frontend_waits: bool,
) {
    if frontend_waits {
        let closed: Vec<String> = block_ids.iter().chain(gone).cloned().collect();
        queue_member_deletes(state, tab_id, &closed).await;
    } else if let Some((_, visible_block_id)) = leaf_to_delete {
        if let Err(reason) =
            crate::server::service::layout_helpers::queue_source_layout_delete(state, tab_id, visible_block_id).await
        {
            tracing::warn!(
                tab_id = %tab_id,
                block_id = %visible_block_id,
                "[saga] ClosePane: queue_source_layout_delete failed (best-effort): {}",
                reason
            );
        }
    }
}

/// Serialises tab closes within one workspace, from `delete_tab`'s last-tab
/// pre-check through its `DeleteTab` dispatch (spec §9.5), and a move that could
/// make the closing tab the last one ([`wait_to_take_a_tab`]). One lock per
/// workspace id; entries are tiny and bounded by the number of workspaces.
pub(crate) async fn workspace_close_lock(workspace_id: &str) -> tokio::sync::OwnedMutexGuard<()> {
    static LOCKS: std::sync::LazyLock<
        std::sync::Mutex<std::collections::HashMap<String, std::sync::Arc<tokio::sync::Mutex<()>>>>,
    > = std::sync::LazyLock::new(Default::default);
    let lock = LOCKS
        .lock()
        .unwrap()
        .entry(workspace_id.to_string())
        .or_default()
        .clone();
    lock.lock_owned().await
}

/// Before a tab is taken out of a window (torn off, or dragged to another one): a close under way there was checked not to
/// be of its last tab, so a move that could leave it as the last waits for it, with the lock held for the move. A window
/// with a tab to spare is not held up: a close can take seconds, and the person is dragging.
pub(crate) async fn wait_to_take_a_tab(state: &AppState, workspace_id: &str) -> Option<tokio::sync::OwnedMutexGuard<()>> {
    let tabs = state.srv_state.lock().await.workspaces.get(workspace_id).map_or(0, |w| w.tab_ids.len());
    if tabs > 2 {
        return None;
    }
    Some(workspace_close_lock(workspace_id).await)
}

/// The requested ids that no longer existed when this close began.
fn gone_before(requested: &[String], present: &[String]) -> Vec<String> {
    requested.iter().filter(|id| !present.contains(id)).cloned().collect()
}

/// One frontend `delete` per closed member, in one batch (best-effort: the
/// blocks are already gone).
async fn queue_member_deletes(state: &AppState, tab_id: &str, block_ids: &[String]) {
    if block_ids.is_empty() {
        return;
    }
    let actions = block_ids
        .iter()
        .map(|id| crate::server::service::layout_helpers::source_delete_action(id))
        .collect();
    if let Err(reason) = crate::server::service::reducer_helpers::queue_layout_actions_via_reducer(state, tab_id, actions).await {
        tracing::warn!(tab_id = %tab_id, "[saga] ClosePane: queueing frontend deletes failed (best-effort): {}", reason);
    }
}

#[cfg(test)]
pub(crate) use crate::backend::shutdown_events::EVENT_AGENT_SHUTDOWN;
pub use crate::backend::shutdown_events::{ShutdownExtra, ShutdownLineEvent, ShutdownProcess};

/// The extra for a line about one of the agent's processes.
pub(crate) fn process_extra(pid: u32, command: &str, outcome: &str) -> ShutdownExtra {
    ShutdownExtra { process: Some(ShutdownProcess { pid, name: short_command(command), outcome: outcome.to_string() }), ..Default::default() }
}

/// Orders the lines: strictly increasing across the process, so per block too.
static SHUTDOWN_SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);

/// Display lines stay one short line (spec §12.1).
const SHUTDOWN_LINE_MAX: usize = 80;

fn clip(s: &str, max: usize) -> String {
    if s.chars().count() <= max {
        return s.to_string();
    }
    let mut out: String = s.chars().take(max.saturating_sub(1)).collect();
    out.push('…');
    out
}

/// The program and its first arguments — enough to recognise it.
pub(crate) fn short_command(command: &str) -> String {
    let command = command.trim();
    if command.is_empty() {
        return "process".to_string();
    }
    clip(command, 48)
}

pub(crate) fn process_line(command: &str, pid: u32, killed: bool) -> String {
    clip(&format!("{} (pid {pid}) — {}", short_command(command), if killed { "killed" } else { "stopped" }), SHUTDOWN_LINE_MAX)
}

/// The agent-process line for a shutdown outcome: `(step, text, extra)`.
pub(crate) fn exit_line(
    label: &str,
    outcome: &blockcontroller::StopOutcome,
    elapsed: std::time::Duration,
) -> (&'static str, String, ShutdownExtra) {
    use blockcontroller::StopOutcome::*;
    match outcome {
        Killed => (
            "kill",
            clip(&format!("{label} — killed after {} s", elapsed.as_secs().max(1)), SHUTDOWN_LINE_MAX),
            ShutdownExtra { forced_after_ms: Some(elapsed.as_millis() as u64), ..Default::default() },
        ),
        Exited => ("exit", clip(&format!("{label} — exited"), SHUTDOWN_LINE_MAX), ShutdownExtra::default()),
        Stopped => ("exit", clip(&format!("{label} — stopped"), SHUTDOWN_LINE_MAX), ShutdownExtra::default()),
        NotRunning => ("exit", clip(&format!("{label} — was not running"), SHUTDOWN_LINE_MAX), ShutdownExtra::default()),
    }
}

/// Publish one `agent:shutdown` line, scoped to the block. Display only: the
/// saga's own result stays the source of truth.
pub(crate) fn publish_shutdown(state: &AppState, block_id: &str, step: &str, text: String, extra: ShutdownExtra) {
    let line = ShutdownLineEvent {
        block_id: block_id.to_string(),
        seq: SHUTDOWN_SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed),
        step: step.to_string(),
        text,
        extra,
    };
    state.broker.publish_event::<crate::backend::mps_events::AgentShutdown>(&line, vec![format!("block:{block_id}")], 0);
}

/// A close that failed after its shutdown: the pane stays open showing why.
pub(crate) fn publish_shutdown_error(state: &AppState, block_id: &str, reason: &str) {
    publish_shutdown(
        state,
        block_id,
        "error",
        clip(&format!("couldn't close: {reason}"), SHUTDOWN_LINE_MAX),
        ShutdownExtra { error: Some(reason.to_string()), ..Default::default() },
    );
}

/// Clear `session:active_pid` (so the next boot doesn't read this as an
/// interrupted session) and mark the local instance row stopped. The session
/// id itself is left everywhere it is — block meta, instance row, shared
/// registry — so reopening the agent resumes it (spec §4.2 step 6).
pub(crate) fn save_final_state(state: &AppState, block_id: &str) {
    use crate::backend::blockcontroller::session_recovery;

    let has_active_pid = state
        .mstore
        .get::<crate::backend::obj::Block>(block_id)
        .ok()
        .flatten()
        .is_some_and(|b| {
            b.meta
                .get(session_recovery::META_SESSION_ACTIVE_PID)
                .is_some_and(|v| !v.is_null())
        });
    if has_active_pid {
        session_recovery::clear_active_pid(&state.mstore, block_id);
    }

    match state.mstore.instance_get_by_block_id(block_id) {
        Ok(Some(instance)) => {
            let now_ms = agentmux_common::time::now_ms();
            let upd = crate::backend::storage::agents::InstanceUpdate {
                status: Some(
                    crate::backend::storage::agents::InstanceStatus::Stopped
                        .as_str()
                        .to_string(),
                ),
                ended_at: Some(now_ms),
                ..Default::default()
            };
            if let Err(e) = state.mstore.instance_update_partial(&instance.id, &upd) {
                tracing::warn!(
                    block_id = %block_id,
                    instance_id = %instance.id,
                    error = %e,
                    "ClosePane: failed to mark instance stopped"
                );
            }
        }
        Ok(None) => {}
        Err(e) => {
            tracing::debug!(block_id = %block_id, error = %e, "ClosePane: instance lookup failed");
        }
    }
}

/// After the saga: purge the block's persisted broker history and its tool
/// statuses, and lift the respawn guard. If the block somehow survived
/// (dispatch failed), it keeps its stopped state and can be closed again.
pub(crate) async fn finish_close(state: &AppState, block_id: &str) {
    let gone = !state.srv_state.lock().await.blocks.contains_key(block_id);
    if gone {
        state.broker.purge_scope(&format!("block:{}", block_id));
        state.dock_snapshots.evict_block(block_id);
    }
    blockcontroller::unmark_closing(block_id);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backend::obj::Block;
    use crate::server::tests::{dispatch_apply, test_state};
    use agentmux_common::ipc::Event;

    async fn seed_tab(state: &AppState) -> (String, String) {
        let ws_id = dispatch_apply(state, Command::CreateWorkspace { name: "w".into() })
            .await
            .iter()
            .find_map(|e| match e {
                Event::WorkspaceCreated { workspace_id, .. } => Some(workspace_id.clone()),
                _ => None,
            })
            .unwrap();
        let tab_id = dispatch_apply(
            state,
            Command::CreateTab {
                workspace_id: ws_id.clone(),
                name: "t".into(),
            },
        )
        .await
        .iter()
        .find_map(|e| match e {
            Event::TabCreated { tab_id, .. } => Some(tab_id.clone()),
            _ => None,
        })
        .unwrap();
        (ws_id, tab_id)
    }

    async fn seed_block(state: &AppState, tab_id: &str) -> String {
        dispatch_apply(
            state,
            Command::CreateBlock {
                tab_id: tab_id.to_string(),
                meta: serde_json::Value::Null,
            },
        )
        .await
        .iter()
        .find_map(|e| match e {
            Event::BlockCreated { block_id, .. } => Some(block_id.clone()),
            _ => None,
        })
        .unwrap()
    }

    fn stack_leaf(id: &str, stack: &[&str], visible: &str) -> agentmux_common::LayoutNode {
        agentmux_common::LayoutNode {
            id: id.into(),
            data: Some(agentmux_common::LayoutNodeData {
                block_id: visible.to_string(),
                block_stack: stack.iter().map(|s| s.to_string()).collect(),
                active_block_id: visible.to_string(),
                ..Default::default()
            }),
            ..Default::default()
        }
    }

    async fn set_tree(state: &AppState, tab_id: &str, tree: agentmux_common::LayoutNode) {
        dispatch_apply(
            state,
            Command::LayoutSetTree {
                tab_id: tab_id.to_string(),
                new_tree: Some(tree),
                correlation_id: String::new(),
                slices: None,
            },
        )
        .await;
    }

    fn queued_deletes(state: &AppState, tab_id: &str) -> Vec<String> {
        let tab = state.mstore.must_get::<crate::backend::obj::Tab>(tab_id).unwrap();
        let layout = state
            .mstore
            .must_get::<crate::backend::obj::LayoutState>(&tab.layoutstate)
            .unwrap();
        layout
            .pendingbackendactions
            .unwrap_or_default()
            .into_iter()
            .filter(|a| a.actiontype == "delete")
            .map(|a| a.blockid)
            .collect()
    }

    /// The incident (spec §2): a pane holding [A, B, C] with A visible. Closing
    /// it must remove all three blocks, not just A, and prune the leaf once.
    #[tokio::test]
    async fn a_waiting_frontend_gets_one_delete_per_member_for_a_whole_pane() {
        let state = test_state();
        let (_ws, tab_id) = seed_tab(&state).await;
        let a = seed_block(&state, &tab_id).await;
        let b = seed_block(&state, &tab_id).await;
        set_tree(&state, &tab_id, stack_leaf("leaf", &[&a, &b], &a)).await;

        let out = run_with(&state, vec![a.clone(), b.clone()], CloseOpts { frontend_waits: true, ..Default::default() }).await.unwrap();
        assert_eq!(out["leaf_removed"], true);
        // The frontend still shows both tabs: one `delete` each, the last
        // taking the pane — never only the visible one (§5.5).
        assert_eq!(queued_deletes(&state, &tab_id), vec![a.clone(), b.clone()]);
    }

    /// The empty spot a closed default agent pane left now and then: the frontend shows srv's stored
    /// tree whenever its own differs, and it reads that row when the queued `delete` reaches it. So
    /// srv's tree must lose the pane BEFORE the `delete` is queued; queued first, the row the frontend
    /// read still held the pane and it showed it again with its block gone.
    #[tokio::test]
    async fn the_tree_loses_the_pane_before_a_waiting_frontend_is_told() {
        let state = test_state();
        let (_ws, tab_id) = seed_tab(&state).await;
        let a = seed_block(&state, &tab_id).await;
        let b = seed_block(&state, &tab_id).await;
        let tree = agentmux_common::LayoutNode {
            id: "root".into(),
            children: vec![stack_leaf("agent", &[&a], &a), stack_leaf("other", &[&b], &b)],
            ..Default::default()
        };
        set_tree(&state, &tab_id, tree).await;
        let mut events = state.srv_events_tx.subscribe();

        run_with(&state, vec![a.clone()], CloseOpts { frontend_waits: true, ..Default::default() }).await.unwrap();

        let mut seen = Vec::new();
        while let Ok(ev) = events.try_recv() {
            match ev {
                Event::LayoutNodeDeleted { .. } => seen.push("tree"),
                Event::LayoutBackendActionsQueued { .. } => seen.push("queued"),
                _ => {}
            }
        }
        assert_eq!(seen, vec!["tree", "queued"], "the row that holds the delete already holds the pruned tree");
        assert_eq!(queued_deletes(&state, &tab_id), vec![a.clone()]);
    }

    #[tokio::test]
    async fn a_waiting_frontend_is_told_about_one_closed_tab_of_a_kept_pane() {
        let state = test_state();
        let (_ws, tab_id) = seed_tab(&state).await;
        let a = seed_block(&state, &tab_id).await;
        let b = seed_block(&state, &tab_id).await;
        set_tree(&state, &tab_id, stack_leaf("leaf", &[&a, &b], &a)).await;

        let out = run_with(&state, vec![a.clone()], CloseOpts { frontend_waits: true, ..Default::default() }).await.unwrap();
        assert_eq!(out["leaf_removed"], false);
        assert!(state.srv_state.lock().await.blocks.contains_key(&b), "sibling survives");
        assert_eq!(queued_deletes(&state, &tab_id), vec![a.clone()], "the kept pane drops just that tab");
        // srv's stored tree drops it too: the frontend shows that tree when
        // its own differs, and a member left in it came back as "(No View)".
        assert_eq!(stored_stack(&state, &tab_id), (vec![b.clone()], b.clone()));
    }

    /// The stored layout's one leaf: its tabs and the visible one.
    fn stored_stack(state: &AppState, tab_id: &str) -> (Vec<String>, String) {
        let tab = state.mstore.must_get::<crate::backend::obj::Tab>(tab_id).unwrap();
        let layout = state.mstore.must_get::<crate::backend::obj::LayoutState>(&tab.layoutstate).unwrap();
        let data = layout.rootnode.and_then(|n| n.data).expect("the pane is kept");
        let stack = if data.block_stack.is_empty() { vec![data.block_id.clone()] } else { data.block_stack };
        (stack, data.block_id)
    }

    /// The shutdown log (§5.5, §12.1): ordered lines scoped to the block,
    /// ending in `done`. A block with no running controller still says so.
    #[tokio::test]
    async fn shutdown_publishes_an_ordered_log_scoped_to_the_block() {
        let state = test_state();
        let seen: std::sync::Arc<std::sync::Mutex<Vec<(Vec<String>, serde_json::Value)>>> = Default::default();
        let sink = seen.clone();
        state.broker.add_observer(std::sync::Arc::new(move |ev: &crate::backend::mps::MuxEvent| {
            if ev.event == EVENT_AGENT_SHUTDOWN {
                sink.lock().unwrap().push((ev.scopes.clone(), ev.data.clone().unwrap_or_default()));
            }
        }));
        let (_ws, tab_id) = seed_tab(&state).await;
        let a = seed_block(&state, &tab_id).await;
        set_tree(&state, &tab_id, stack_leaf("leaf", &[&a], &a)).await;

        run(&state, vec![a.clone()]).await.unwrap();

        let seen = seen.lock().unwrap();
        let steps: Vec<&str> = seen.iter().map(|(_, d)| d["step"].as_str().unwrap()).collect();
        assert_eq!(steps, vec!["exit", "saved", "done"]);
        assert_eq!(seen[0].1["text"], "agent — was not running");
        assert!(seen.iter().all(|(scopes, d)| scopes == &vec![format!("block:{a}")] && d["block_id"] == a.as_str()));
        let seqs: Vec<u64> = seen.iter().map(|(_, d)| d["seq"].as_u64().unwrap()).collect();
        assert!(seqs.windows(2).all(|w| w[0] < w[1]), "strictly increasing: {seqs:?}");
    }

    #[test]
    fn shutdown_lines_stay_short_and_say_what_happened() {
        let (step, text, extra) =
            exit_line("Camper", &blockcontroller::StopOutcome::Killed, std::time::Duration::from_millis(5_200));
        assert_eq!((step, text.as_str()), ("kill", "Camper — killed after 5 s"));
        assert_eq!(extra.forced_after_ms, Some(5_200));
        assert_eq!(exit_line("Camper", &blockcontroller::StopOutcome::Exited, Default::default()).1, "Camper — exited");
        assert_eq!(process_line("node dev-server.js", 4312, false), "node dev-server.js (pid 4312) — stopped");
        let long = process_line(&"x".repeat(200), 1, true);
        assert!(long.chars().count() <= SHUTDOWN_LINE_MAX && long.ends_with("— killed"), "{long}");
        assert_eq!(short_command("   "), "process");
    }

    /// ReAgent P1 on #3784: a waiting frontend is told to drop members that
    /// were already gone, not left showing them with nothing behind.
    #[tokio::test]
    async fn a_waiting_frontend_also_drops_members_that_were_already_gone() {
        let state = test_state();
        let (_ws, tab_id) = seed_tab(&state).await;
        let a = seed_block(&state, &tab_id).await;
        let b = seed_block(&state, &tab_id).await;
        set_tree(&state, &tab_id, stack_leaf("leaf", &[&a, &b], &a)).await;
        run(&state, vec![b.clone()]).await.unwrap(); // b closed elsewhere first
        let before = queued_deletes(&state, &tab_id).len();

        run_with(&state, vec![a.clone(), b.clone()], CloseOpts { frontend_waits: true, ..Default::default() }).await.unwrap();
        let queued = queued_deletes(&state, &tab_id);
        assert_eq!(&queued[before..], &[a.clone(), b.clone()], "both leave the waiting frontend");
    }

    #[test]
    fn gone_before_lists_requested_ids_missing_at_the_start() {
        let ids = vec!["a".to_string(), "b".to_string(), "c".to_string()];
        assert_eq!(gone_before(&ids, &["a".to_string(), "c".to_string()]), vec!["b".to_string()]);
        assert!(gone_before(&ids, &ids).is_empty());
    }

    #[tokio::test]
    async fn closing_a_stacked_pane_removes_every_member() {
        let state = test_state();
        let (_ws, tab_id) = seed_tab(&state).await;
        let a = seed_block(&state, &tab_id).await;
        let b = seed_block(&state, &tab_id).await;
        let c = seed_block(&state, &tab_id).await;
        set_tree(&state, &tab_id, stack_leaf("leaf", &[&a, &b, &c], &a)).await;

        let out = run(&state, vec![a.clone(), b.clone(), c.clone()]).await.unwrap();
        assert_eq!(out["leaf_removed"], true);

        {
            let s = state.srv_state.lock().await;
            for id in [&a, &b, &c] {
                assert!(!s.blocks.contains_key(id), "block {id} must be deleted");
            }
            assert!(s.tabs[&tab_id].block_ids.is_empty(), "no member left in tab.blockids");
            assert!(s.tabs[&tab_id].rootnode.is_none(), "leaf pruned");
        }
        for id in [&a, &b, &c] {
            assert!(state.mstore.get::<Block>(id).unwrap().is_none());
            assert!(!blockcontroller::is_closing(id), "respawn guard lifted after close");
        }
        assert_eq!(queued_deletes(&state, &tab_id), vec![a.clone()], "one frontend prune, for the visible block");
    }

    /// Closing one tab of a stack (the tab's own ×) must leave the pane and its
    /// other tabs alone — even when the closed tab is the visible one in the
    /// backend's copy of the tree.
    #[tokio::test]
    async fn closing_one_member_keeps_the_pane_and_its_siblings() {
        let state = test_state();
        let (_ws, tab_id) = seed_tab(&state).await;
        let a = seed_block(&state, &tab_id).await;
        let b = seed_block(&state, &tab_id).await;
        set_tree(&state, &tab_id, stack_leaf("leaf", &[&a, &b], &a)).await;

        let out = run(&state, vec![a.clone()]).await.unwrap();
        assert_eq!(out["leaf_removed"], false);

        let s = state.srv_state.lock().await;
        assert!(!s.blocks.contains_key(&a));
        assert!(s.blocks.contains_key(&b), "sibling survives");
        assert_eq!(s.tabs[&tab_id].block_ids, vec![b.clone()]);
        assert!(s.tabs[&tab_id].rootnode.is_some(), "pane survives");
        drop(s);
        assert!(queued_deletes(&state, &tab_id).is_empty());
        assert_eq!(stored_stack(&state, &tab_id), (vec![b.clone()], b.clone()), "and leaves srv's tree");
    }

    fn sample_agent(id: &str) -> crate::backend::storage::agents::AgentDefinition {
        crate::backend::storage::agents::AgentDefinition {
            icon: "✦".to_string(),
            ..crate::backend::storage::agents::test_agent_def(id, id, "claude", "host", 0, "")
        }
    }

    /// Ordering (spec §4.2): final state is saved while the block still
    /// exists — `session:active_pid` cleared and the instance row marked
    /// stopped — and the session id is kept.
    #[tokio::test]
    async fn final_state_is_saved_before_the_block_is_deleted() {
        use crate::backend::storage::agents::AgentInstance;
        let state = test_state();
        let (_ws, tab_id) = seed_tab(&state).await;
        let a = seed_block(&state, &tab_id).await;

        let mut meta = crate::backend::obj::MetaMapType::new();
        meta.insert(
            crate::backend::blockcontroller::session_recovery::META_SESSION_ACTIVE_PID.to_string(),
            serde_json::json!(4242),
        );
        crate::server::service::update_object_meta(&state.mstore, &format!("block:{a}"), &meta).unwrap();

        let mut def = sample_agent("def-close");
        state.mstore.agent_def_insert(&mut def).unwrap();
        state
            .mstore
            .instance_create(&AgentInstance {
                session_id: "sess-keep".to_string(),
                ..crate::backend::storage::agents::test_agent_instance("def-close", "def-close", &a, 1000)
            })
            .unwrap();

        // Run only the pre-delete half and observe the block while it exists.
        crate::sagas::agent_teardown::run_many(&state, std::slice::from_ref(&a), crate::sagas::agent_teardown::Policy::close()).await;
        let block = state.mstore.get::<Block>(&a).unwrap().expect("block still exists");
        assert!(
            block
                .meta
                .get(crate::backend::blockcontroller::session_recovery::META_SESSION_ACTIVE_PID)
                .is_none_or(|v| v.is_null()),
            "active pid cleared before delete"
        );
        let inst = state.mstore.instance_get_by_block_id(&a).unwrap().unwrap();
        assert_eq!(inst.status, "stopped");
        assert!(inst.ended_at > 0);
        assert_eq!(inst.session_id, "sess-keep", "session id kept for resume");
        assert!(blockcontroller::is_closing(&a), "respawn refused mid-close");
        finish_close(&state, &a).await;
    }

    #[tokio::test]
    async fn rejects_blocks_from_different_tabs() {
        let state = test_state();
        let (ws, tab1) = seed_tab(&state).await;
        let tab2 = dispatch_apply(
            &state,
            Command::CreateTab {
                workspace_id: ws,
                name: "t2".into(),
            },
        )
        .await
        .iter()
        .find_map(|e| match e {
            Event::TabCreated { tab_id, .. } => Some(tab_id.clone()),
            _ => None,
        })
        .unwrap();
        let a = seed_block(&state, &tab1).await;
        let b = seed_block(&state, &tab2).await;
        let err = run(&state, vec![a.clone(), b.clone()]).await.unwrap_err();
        assert!(err.contains("span tabs"), "got: {err}");
        let s = state.srv_state.lock().await;
        assert!(s.blocks.contains_key(&a) && s.blocks.contains_key(&b), "nothing closed");
    }

    #[tokio::test]
    async fn skips_ids_that_are_already_gone() {
        let state = test_state();
        let (_ws, tab_id) = seed_tab(&state).await;
        let a = seed_block(&state, &tab_id).await;
        let out = run(&state, vec!["ghost".into(), a.clone()]).await.unwrap();
        assert_eq!(out["block_ids"], json!([a]));
        let err = run(&state, vec!["ghost".into()]).await.unwrap_err();
        assert!(err.contains("block not found"), "got: {err}");
    }

    /// A controller whose graceful shutdown takes `delay`.
    struct SlowStop {
        block_id: String,
        delay: std::time::Duration,
    }

    impl blockcontroller::Controller for SlowStop {
        fn start(&self, _: crate::backend::obj::MetaMapType, _: Option<Value>, _: bool) -> Result<(), String> {
            Ok(())
        }
        fn stop(&self, _: bool, _: &str) -> Result<(), String> {
            Ok(())
        }
        fn shutdown(&self, _deadline: std::time::Instant) -> blockcontroller::ShutdownFuture {
            let delay = self.delay;
            Box::pin(async move {
                tokio::time::sleep(delay).await;
                blockcontroller::StopOutcome::Exited
            })
        }
        fn get_runtime_status(&self) -> blockcontroller::BlockControllerRuntimeStatus {
            blockcontroller::BlockControllerRuntimeStatus {
                blockid: self.block_id.clone(),
                ..Default::default()
            }
        }
        fn send_input(&self, _: blockcontroller::BlockInputUnion, _: Option<u64>) -> Result<(), String> {
            Ok(())
        }
        fn controller_type(&self) -> &str {
            "slow-stop-test"
        }
        fn block_id(&self) -> &str {
            &self.block_id
        }
        fn as_any(&self) -> &dyn std::any::Any {
            self
        }
    }

    fn register_slow(block_id: &str, delay_ms: u64) {
        blockcontroller::register_controller(
            block_id,
            std::sync::Arc::new(SlowStop {
                block_id: block_id.to_string(),
                delay: std::time::Duration::from_millis(delay_ms),
            }),
        );
    }

    #[tokio::test]
    async fn a_terminal_released_at_exit_loses_its_controller_first_and_keeps_its_pane() {
        let state = test_state();
        let (_ws, tab_id) = seed_tab(&state).await;
        let a = seed_block(&state, &tab_id).await;
        register_slow(&a, 0);
        state.process_tracker.mark_persons_terminal(&a);
        crate::sagas::agent_teardown::release_persons_terminals(&state);
        assert!(blockcontroller::get_controller(&a).is_none(), "a controller still registered closes its pane");
        assert!(state.mstore.get::<Block>(&a).unwrap().is_some(), "the pane is there at the next start");
    }

    /// Spec §9.2: agents in one close stop concurrently under one deadline.
    /// Three that each take 1s finish in about 1s, not 3s.
    #[tokio::test]
    async fn agents_in_one_close_stop_concurrently() {
        let state = test_state();
        let (_ws, tab_id) = seed_tab(&state).await;
        let mut ids = Vec::new();
        for _ in 0..3 {
            let id = seed_block(&state, &tab_id).await;
            register_slow(&id, 1000);
            ids.push(id);
        }
        let started = std::time::Instant::now();
        crate::sagas::agent_teardown::run_many(&state, &ids, crate::sagas::agent_teardown::Policy::close()).await;
        let elapsed = started.elapsed();
        assert!(elapsed < std::time::Duration::from_millis(2500), "sequential? took {elapsed:?}");
        for id in &ids {
            assert!(blockcontroller::get_controller(id).is_none(), "controller removed");
            finish_close(&state, id).await;
        }
    }

    /// A teardown finishes even when its caller is dropped mid-way: the
    /// host gives `CloseWindow` 2 s and then hangs up, which drops the
    /// handler, and a graceful close takes longer than that.
    #[tokio::test]
    async fn a_teardown_outlives_a_dropped_caller() {
        let state = test_state();
        let (_ws, tab_id) = seed_tab(&state).await;
        let a = seed_block(&state, &tab_id).await;
        register_slow(&a, 500);
        let caller = {
            let (st, a) = (state.clone(), a.clone());
            tokio::spawn(async move {
                crate::sagas::agent_teardown::run_many(&st, std::slice::from_ref(&a), crate::sagas::agent_teardown::Policy::close())
                    .await;
            })
        };
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
        caller.abort();
        let until = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while !(blockcontroller::is_closing(&a) && !blockcontroller::closing_blocks_still_running().contains(&a)) {
            assert!(std::time::Instant::now() < until, "the teardown was cut short with its caller");
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
        assert!(blockcontroller::get_controller(&a).is_none());
        finish_close(&state, &a).await;
    }

    /// The tool status cache had no eviction with the pane: a closed pane's tool calls stayed
    /// until the process ended.
    #[tokio::test]
    async fn a_closed_pane_takes_its_tool_statuses_and_a_surviving_one_keeps_them() {
        let state = test_state();
        let (_ws, tab_id) = seed_tab(&state).await;
        let kept = seed_block(&state, &tab_id).await;
        let gone = "a-block-that-was-deleted".to_string();
        for id in [&kept, &gone] {
            state.dock_snapshots.push_delta(
                id,
                crate::backend::dock_snapshot::DockNodeSnapshot {
                    node_id: "n1".to_string(),
                    tool_name: "Bash".to_string(),
                    status: "running".to_string(),
                    timestamp: None,
                    observed_at: 1,
                    run_in_background: None,
                },
            );
        }
        finish_close(&state, &gone).await;
        finish_close(&state, &kept).await;
        assert!(state.dock_snapshots.get(&gone, 2).is_empty(), "the deleted block's statuses went with it");
        assert_eq!(state.dock_snapshots.get(&kept, 2).len(), 1, "a block that is still there keeps its own");
    }

    /// Agent teardown spec §6.6: a pane close takes its PtyShell drawers
    /// (sub-blocks) server-side, whether or not the pane is mounted to send
    /// `deletesubblock`.
    #[tokio::test]
    async fn a_pane_close_takes_its_drawers() {
        let state = test_state();
        let (_ws, tab_id) = seed_tab(&state).await;
        let a = seed_block(&state, &tab_id).await;
        let drawer = format!("drawer-of-{a}");
        let mut block = state.mstore.must_get::<crate::backend::obj::Block>(&a).unwrap();
        block.subblockids = Some(vec![drawer.clone()]);
        state.mstore.update(&mut block).unwrap();
        register_slow(&a, 0);
        register_slow(&drawer, 0);

        crate::sagas::agent_teardown::run_many(&state, std::slice::from_ref(&a), crate::sagas::agent_teardown::Policy::close()).await;
        assert!(blockcontroller::get_controller(&drawer).is_none(), "the drawer's controller is gone");
        assert!(blockcontroller::get_controller(&a).is_none());
        assert!(!blockcontroller::is_closing(&drawer), "a drawer isn't left unable to respawn");
        finish_close(&state, &a).await;
    }

    /// Agent teardown spec §7.4: Stop keeps the agent's background tasks
    /// unless asked, and stops them (tree and all) when asked. The block and
    /// its record stay either way.
    #[tokio::test]
    async fn stop_keeps_background_tasks_unless_asked() {
        let state = test_state();
        let (_ws, tab_id) = seed_tab(&state).await;
        let a = seed_block(&state, &tab_id).await;
        // A stand-in dev server, its own process group like bashwrap's.
        #[cfg(windows)]
        let mut dev = std::process::Command::new("cmd").args(["/C", "ping -n 30 127.0.0.1 > nul"]).spawn().unwrap();
        #[cfg(unix)]
        let mut dev = {
            use std::os::unix::process::CommandExt as _;
            std::process::Command::new("sh").args(["-c", "sleep 30"]).process_group(0).spawn().unwrap()
        };
        let now = agentmux_common::time::now_ms() as i64;
        state.mstore.background_task_observe("bg-dev", &a, "task dev", now, now).unwrap();
        state.mstore.background_task_set_pid("bg-dev", dev.id() as i64).unwrap();

        register_slow(&a, 0);
        let kept = crate::sagas::agent_teardown::stop(&state, &a, true, Some(false)).await.unwrap();
        assert_eq!(kept.stopped_background, 0);
        assert!(dev.try_wait().unwrap().is_none(), "kept running");

        register_slow(&a, 0);
        let stopped = crate::sagas::agent_teardown::stop(&state, &a, true, Some(true)).await.unwrap();
        assert_eq!(stopped.stopped_background, 1);
        let until = std::time::Instant::now() + std::time::Duration::from_secs(10);
        while dev.try_wait().unwrap().is_none() && std::time::Instant::now() < until {
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        assert!(dev.try_wait().unwrap().is_some(), "the background task was stopped");
        assert!(state.srv_state.lock().await.blocks.contains_key(&a), "Stop keeps the block");
        assert!(
            crate::sagas::agent_teardown::stop(&state, "no-such-block", true, None).await.unwrap_err().starts_with("NOT_RUNNING"),
        );
        blockcontroller::delete_controller(&a);
    }

    /// A program that a finished command left running is no declared task, and its own starter is gone. It is background
    /// work like any other: kept, or ended when that is asked.
    #[cfg(windows)]
    #[tokio::test]
    async fn a_stop_keeps_or_ends_what_a_finished_command_left_running() {
        use std::os::windows::process::CommandExt as _;
        let state = test_state();
        let (_ws, tab_id) = seed_tab(&state).await;
        let a = seed_block(&state, &tab_id).await;
        let mut command = std::process::Command::new("cmd")
            // The last one gives the program the time to join the console, which would end with the command.
            .raw_arg("/C ping -n 2 127.0.0.1 & start /b ping -n 60 127.0.0.53 & ping -n 2 127.0.0.1")
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .spawn()
            .unwrap();
        state.process_tracker.assign_kind(&a, command.id(), true).unwrap();
        command.wait().unwrap();
        let left = || state.process_tracker.list_block(&a).len();
        assert_eq!(left(), 1);

        register_slow(&a, 0);
        let kept = crate::sagas::agent_teardown::stop(&state, &a, true, Some(false)).await.unwrap();
        assert_eq!((kept.stopped_background, left()), (0, 1));

        register_slow(&a, 0);
        let stopped = crate::sagas::agent_teardown::stop(&state, &a, true, Some(true)).await.unwrap();
        let still = left();
        state.process_tracker.remove(&a);
        assert_eq!(still, 0, "it goes on although background work was to end");
        assert!(stopped.stopped_background >= 1);
        blockcontroller::delete_controller(&a);
    }

    /// A controller whose stop fails.
    struct FailingStop(String);

    impl blockcontroller::Controller for FailingStop {
        fn start(&self, _: crate::backend::obj::MetaMapType, _: Option<Value>, _: bool) -> Result<(), String> {
            Ok(())
        }
        fn stop(&self, _: bool, _: &str) -> Result<(), String> {
            Err("stop_subprocess: no such process".into())
        }
        fn get_runtime_status(&self) -> blockcontroller::BlockControllerRuntimeStatus {
            blockcontroller::BlockControllerRuntimeStatus { blockid: self.0.clone(), ..Default::default() }
        }
        fn send_input(&self, _: blockcontroller::BlockInputUnion, _: Option<u64>) -> Result<(), String> {
            Ok(())
        }
        fn controller_type(&self) -> &str {
            "failing-stop-test"
        }
        fn block_id(&self) -> &str {
            &self.0
        }
        fn as_any(&self) -> &dyn std::any::Any {
            self
        }
    }

    /// ReAgent P1 on #4174: a Stop whose CLI stop fails reports the error and
    /// touches nothing else; the agent is still running, so its background
    /// tasks (and claims) stay.
    #[tokio::test]
    async fn a_failed_stop_is_an_error_and_keeps_everything() {
        let state = test_state();
        let (_ws, tab_id) = seed_tab(&state).await;
        let a = seed_block(&state, &tab_id).await;
        #[cfg(windows)]
        let mut dev = std::process::Command::new("cmd").args(["/C", "ping -n 30 127.0.0.1 > nul"]).spawn().unwrap();
        #[cfg(unix)]
        let mut dev = {
            use std::os::unix::process::CommandExt as _;
            std::process::Command::new("sh").args(["-c", "sleep 30"]).process_group(0).spawn().unwrap()
        };
        let now = agentmux_common::time::now_ms() as i64;
        state.mstore.background_task_observe("bg-keep", &a, "task dev", now, now).unwrap();
        state.mstore.background_task_set_pid("bg-keep", dev.id() as i64).unwrap();
        blockcontroller::register_controller(&a, std::sync::Arc::new(FailingStop(a.clone())));

        let err = crate::sagas::agent_teardown::stop(&state, &a, true, Some(true)).await.unwrap_err();
        assert!(err.contains("no such process"), "the stop's own error: {err}");
        std::thread::sleep(std::time::Duration::from_millis(300));
        assert!(dev.try_wait().unwrap().is_none(), "the background task was not stopped");

        blockcontroller::take_controller(&a);
        let _ = dev.kill();
        let _ = dev.wait();
    }

    /// App exit lists every controller; a drawer is left to its parent's
    /// cascade, not torn down twice at once (ReAgent P2 on #4164).
    #[tokio::test]
    async fn app_exit_leaves_drawers_to_their_parent() {
        let state = test_state();
        let (_ws, tab_id) = seed_tab(&state).await;
        let a = seed_block(&state, &tab_id).await;
        let b = seed_block(&state, &tab_id).await;
        let drawer = format!("drawer-of-{a}");
        let mut block = state.mstore.must_get::<crate::backend::obj::Block>(&a).unwrap();
        block.subblockids = Some(vec![drawer.clone()]);
        state.mstore.update(&mut block).unwrap();
        let ids = crate::sagas::agent_teardown::without_sub_blocks(&state, vec![a.clone(), drawer, b.clone()]);
        assert_eq!(ids, vec![a, b]);
    }

    /// Spec §9.5: closing the last window tab is refused BEFORE any agent in
    /// it is stopped — otherwise a refused close leaves a tab of stopped
    /// agents.
    #[tokio::test]
    async fn last_tab_close_is_refused_without_stopping_its_agents() {
        let state = test_state();
        let (ws, tab_id) = seed_tab(&state).await;
        let a = seed_block(&state, &tab_id).await;
        register_slow(&a, 0);

        let err = crate::sagas::delete_tab::run(&state, ws, tab_id).await.unwrap_err();
        assert!(err.contains("last tab"), "got: {err}");
        assert!(blockcontroller::get_controller(&a).is_some(), "agent must not be stopped");
        assert!(!blockcontroller::is_closing(&a));
        blockcontroller::delete_controller(&a);
    }

    /// Closing a window tab stops its agents (through the shared shutdown)
    /// and deletes the tab.
    #[tokio::test]
    async fn window_tab_close_stops_its_agents() {
        let state = test_state();
        let (ws, tab1) = seed_tab(&state).await;
        let tab2 = dispatch_apply(
            &state,
            Command::CreateTab {
                workspace_id: ws.clone(),
                name: "t2".into(),
            },
        )
        .await
        .iter()
        .find_map(|e| match e {
            Event::TabCreated { tab_id, .. } => Some(tab_id.clone()),
            _ => None,
        })
        .unwrap();
        let a = seed_block(&state, &tab2).await;
        let b = seed_block(&state, &tab2).await;
        register_slow(&a, 300);
        register_slow(&b, 300);

        crate::sagas::delete_tab::run(&state, ws, tab2.clone()).await.unwrap();

        assert!(blockcontroller::get_controller(&a).is_none());
        assert!(blockcontroller::get_controller(&b).is_none());
        assert!(!blockcontroller::is_closing(&a) && !blockcontroller::is_closing(&b));
        let s = state.srv_state.lock().await;
        assert!(!s.tabs.contains_key(&tab2));
        assert!(s.tabs.contains_key(&tab1));
    }

    /// A reopen racing a close waits for the old process instead of calling
    /// it gone the moment its controller leaves the registry (spec §9.6).
    #[tokio::test]
    async fn waiting_on_a_closing_block_returns_once_it_has_stopped() {
        let id = format!("closing-wait-{}", uuid::Uuid::new_v4());
        blockcontroller::mark_closing(&id);
        let waiter_id = id.clone();
        let waiter = tokio::spawn(async move {
            let started = std::time::Instant::now();
            blockcontroller::wait_closing_stopped(&waiter_id, std::time::Duration::from_secs(5)).await;
            started.elapsed()
        });
        tokio::time::sleep(std::time::Duration::from_millis(300)).await;
        blockcontroller::mark_closing_stopped(&id);
        let waited = waiter.await.unwrap();
        assert!(waited >= std::time::Duration::from_millis(250), "returned early: {waited:?}");
        assert!(waited < std::time::Duration::from_secs(2), "missed the signal: {waited:?}");
        blockcontroller::unmark_closing(&id);
    }

    #[test]
    fn closing_guard_blocks_resync() {
        let block = Block {
            oid: "closing-guard-blk".to_string(),
            parentoref: String::new(),
            version: 1,
            runtimeopts: None,
            stickers: None,
            meta: {
                let mut m = crate::backend::obj::MetaMapType::new();
                m.insert("controller".to_string(), json!("shell"));
                m
            },
            subblockids: None,
        };
        blockcontroller::mark_closing(&block.oid);
        let err = blockcontroller::resync_controller(
            &block, "tab-1", None, false, true, None, None, None, None, None, None, None,
            std::sync::Arc::from("test-boot"), "test-key", None,
        )
        .unwrap_err();
        blockcontroller::unmark_closing(&block.oid);
        assert!(err.contains("is closing"), "got: {err}");
        assert!(blockcontroller::get_controller(&block.oid).is_none());
    }
}
