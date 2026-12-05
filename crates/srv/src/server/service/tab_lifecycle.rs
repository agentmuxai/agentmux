// Copyright 2025-2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! `workspace` service handlers — tab CRUD (`CreateTab`, `SetActiveTab`,
//! `CloseTab`, `UpdateTabIds`, `ReorderTab`). Split out of `workspace.rs`;
//! see that file's dispatcher for the full method list.

use crate::backend::obj::*;
use crate::backend::service::{self, CloseTabRtnType, WebCallType, WebReturnType};

use super::super::AppState;
use super::reducer_helpers::{
    compensate_via_reducer, dispatch_to_reducer, dispatch_to_reducer_timed, publish_events, ReducerTiming,
};

// Phase E.2c.3b — CreateTab dispatches through the reducer.
// The `pinned` argument from older clients is ignored:
// pinning was a Waveterm feature removed from AgentMux.
// Legacy SQLite databases may still have entries in
// `Workspace.pinnedtabids`; bootstrap merges them into
// `tab_ids` so they behave as regular tabs.
pub(crate) async fn handle_create_tab(state: &AppState, call: &WebCallType) -> WebReturnType {
    let args = &call.args;
    let ws_id: String = match service::get_arg(args, 0) {
        Ok(v) => v,
        Err(e) => return WebReturnType::error(e),
    };
    let tab_name: String = service::get_arg(args, 1).unwrap_or_default();
    let activate: bool = service::get_arg(args, 2).unwrap_or(true);
    // args[3] (`pinned`) intentionally ignored.
    // An empty name stays empty: the reducer picks the next free `Tab {N}`
    // and suffixes any name the workspace already has.
    let events = dispatch_to_reducer(
        state,
        agentmux_common::ipc::Command::CreateTab {
            workspace_id: ws_id.clone(),
            name: tab_name.clone(),
        },
    )
    .await;
    // Surface reducer Error events (e.g., workspace not
    // found) before any persistence work — they're not
    // bug events, they're caller-visible failures, and the
    // generic "did not emit TabCreated" message below would
    // mask the real reason. Matches the SetActiveTab pattern.
    if let Some(err_msg) = events.iter().find_map(|e| match e {
        agentmux_common::ipc::Event::Error { message, .. } => Some(message.clone()),
        _ => None,
    }) {
        return WebReturnType::error(err_msg);
    }
    let tab_id = events.iter().find_map(|e| match e {
        agentmux_common::ipc::Event::TabCreated { tab_id, .. } => Some(tab_id.clone()),
        _ => None,
    });
    if let Err(err) = apply_created_tab(state, &events, &ws_id, tab_id.as_deref()).await {
        return WebReturnType::error(err);
    }
    publish_events(state, &events);
    // If `activate=true` and the reducer didn't auto-activate
    // this as the first tab, dispatch SetActiveTab.
    let auto_activated = events
        .iter()
        .any(|e| matches!(e, agentmux_common::ipc::Event::ActiveTabChanged { .. }));
    if let (true, false, Some(tid)) = (activate, auto_activated, tab_id.as_deref()) {
        activate_created_tab(state, &ws_id, tid).await;
    }
    match tab_id {
        Some(id) => created_tab_answer(state, &ws_id, &id),
        None => WebReturnType::error(
            "CreateTab: reducer did not emit TabCreated".to_string(),
        ),
    }
}

/// Applies the reducer's events to mstore synchronously (forward+compensate on
/// failure — same pattern as CreateWorkspace in E.2c.2): when one fails to
/// persist, the tab just created is deleted again.
async fn apply_created_tab(
    state: &AppState,
    events: &[agentmux_common::ipc::Event],
    ws_id: &str,
    tab_id: Option<&str>,
) -> Result<(), String> {
    let mut apply_err: Option<String> = None;
    for ev in events {
        if let Err(e) = crate::persist_subscriber::apply_event_to_mstore(ev, &state.mstore) {
            apply_err = Some(e.to_string());
            break;
        }
    }
    let Some(err) = apply_err else { return Ok(()) };
    if let Some(tid) = tab_id {
        compensate_via_reducer(
            state,
            agentmux_common::ipc::Command::DeleteTab {
                workspace_id: ws_id.to_string(),
                tab_id: tid.to_string(),
                // Compensation must bypass the last-tab
                // guard to roll back a just-created sole
                // tab when its persist failed (#633).
                force: true,
            },
            &state.mstore,
        )
        .await;
    }
    Err(format!("CreateTab: SQLite write failed: {}", err))
}

/// SetActiveTab for a tab just created. A failure is non-fatal: the tab
/// exists, and the caller can retry the activation; it is only logged.
async fn activate_created_tab(state: &AppState, ws_id: &str, tab_id: &str) {
    let active_events = dispatch_to_reducer(
        state,
        agentmux_common::ipc::Command::SetActiveTab {
            workspace_id: ws_id.to_string(),
            tab_id: tab_id.to_string(),
        },
    )
    .await;
    let mut active_err: Option<String> = None;
    for ev in &active_events {
        if let Err(e) = crate::persist_subscriber::apply_event_to_mstore(ev, &state.mstore) {
            active_err = Some(e.to_string());
            break;
        }
    }
    match active_err {
        None => publish_events(state, &active_events),
        Some(err) => tracing::warn!("CreateTab: post-create activate failed: {}", err),
    }
}

/// The answer to a CreateTab: the new tab's id, with the tab and its workspace as updates.
fn created_tab_answer(state: &AppState, ws_id: &str, id: &str) -> WebReturnType {
    let store = &state.mstore;
    let mut updates = vec![];
    if let Ok(tab) = store.must_get::<Tab>(id) {
        updates.push(MuxObjUpdate {
            updatetype: "update".into(),
            otype: OTYPE_TAB.to_string(),
            oid: id.to_string(),
            obj: Some(mux_obj_to_value(&tab)),
        });
    }
    if let Ok(ws) = store.must_get::<Workspace>(ws_id) {
        updates.push(MuxObjUpdate {
            updatetype: "update".into(),
            otype: OTYPE_WORKSPACE.to_string(),
            oid: ws_id.to_string(),
            obj: Some(mux_obj_to_value(&ws)),
        });
    }
    WebReturnType::success_data_updates(
        serde_json::to_value(id).unwrap_or_default(),
        updates,
    )
}

/// A SetActiveTab that took longer than this is logged with where the time went.
const SLOW_SET_ACTIVE_TAB: std::time::Duration = std::time::Duration::from_millis(200);

/// Whether a SetActiveTab of this total length is logged (#47767).
fn is_slow_set_active_tab(total: std::time::Duration) -> bool {
    total > SLOW_SET_ACTIVE_TAB
}

/// One warn line when SetActiveTab was slow: the total, then the wait for the
/// reducer mutex, the reducer, and the SQLite persist, so a slow tab click in
/// the renderer log can be matched to the backend's share of it (#47767).
fn log_slow_set_active_tab(
    ws_id: &str,
    tab_id: &str,
    total: std::time::Duration,
    timing: &ReducerTiming,
    persist: std::time::Duration,
) {
    if !is_slow_set_active_tab(total) {
        return;
    }
    tracing::warn!(
        ws_id = %ws_id,
        tab_id = %tab_id,
        total_ms = total.as_millis() as u64,
        queue_wait_ms = timing.lock_wait.as_millis() as u64,
        reducer_ms = timing.reducer.as_millis() as u64,
        persist_ms = persist.as_millis() as u64,
        "[tab-switch:srv] SetActiveTab was slow"
    );
}

// Phase E.2c.3 — SetActiveTab routes through the reducer.
// Read-through reads (e.g., GetWorkspace) still hit mstore
// during the migration window, so the synchronous
// apply-to-mstore keeps them consistent.
pub(crate) async fn handle_set_active_tab(state: &AppState, call: &WebCallType) -> WebReturnType {
    let store = &state.mstore;
    let args = &call.args;
    let ws_id: String = match service::get_arg(args, 0) {
        Ok(v) => v,
        Err(e) => return WebReturnType::error(e),
    };
    let tab_id: String = match service::get_arg(args, 1) {
        Ok(v) => v,
        Err(e) => return WebReturnType::error(e),
    };
    // Phase E.2c.3b — pinning was removed from AgentMux
    // (Waveterm legacy). All tabs are regular; dispatch
    // straight through the reducer. Bootstrap merges any
    // legacy `pinnedtabids` into the reducer's `tab_ids` so
    // tabs from older databases are reachable as normal tabs.
    let call_start = std::time::Instant::now();
    let (events, timing) = dispatch_to_reducer_timed(
        state,
        agentmux_common::ipc::Command::SetActiveTab {
            workspace_id: ws_id.clone(),
            tab_id: tab_id.clone(),
        },
    )
    .await;
    // Reducer emits Event::Error on unknown workspace/tab —
    // surface as RPC error.
    if let Some(err_msg) = events.iter().find_map(|e| match e {
        agentmux_common::ipc::Event::Error { message, .. } => Some(message.clone()),
        _ => None,
    }) {
        return WebReturnType::error(err_msg);
    }
    let persist_start = std::time::Instant::now();
    // Apply synchronously. SetActiveTab is reversible at the
    // reducer level (just write back the previous active id),
    // but we don't track the previous id here; if SQLite
    // fails, return the error and accept short-lived
    // divergence on this RPC path. (Acceptable: SetActiveTab
    // is a UI-driven action; the user can retry.)
    let mut apply_err: Option<String> = None;
    for ev in &events {
        if let Err(e) = crate::persist_subscriber::apply_event_to_mstore(ev, store) {
            apply_err = Some(e.to_string());
            break;
        }
    }
    let persist = persist_start.elapsed();
    if let Some(err) = apply_err {
        return WebReturnType::error(format!("SetActiveTab: SQLite write failed: {}", err));
    }
    publish_events(state, &events);
    log_slow_set_active_tab(&ws_id, &tab_id, call_start.elapsed(), &timing, persist);
    if let Ok(ws) = store.must_get::<Workspace>(&ws_id) {
        let update = MuxObjUpdate {
            updatetype: "update".into(),
            otype: OTYPE_WORKSPACE.to_string(),
            oid: ws_id.clone(),
            obj: Some(mux_obj_to_value(&ws)),
        };
        WebReturnType::success_with_updates(vec![update])
    } else {
        WebReturnType::success_empty()
    }
}

// Phase E.5.7 (Step 5 PR 1) — CloseTab via DeleteTab saga.
// Replaces the legacy SQLite-first pattern (wcore::delete_tab
// followed by reducer-sync dispatch) with a saga-driven
// reducer + persist-subscriber flow. The saga also enforces
// the not-the-last-tab pre-condition mirrored from
// TearOffTab; user-facing CloseTab now refuses to drain a
// workspace to zero tabs (callers wanting full teardown
// should issue DeleteWorkspace instead — that path migrates
// in Step 5 PR 2).
pub(crate) async fn handle_close_tab(state: &AppState, call: &WebCallType) -> WebReturnType {
    let store = &state.mstore;
    let args = &call.args;
    let ws_id: String = match service::get_arg(args, 0) {
        Ok(v) => v,
        Err(e) => return WebReturnType::error(e),
    };
    let tab_id: String = match service::get_arg(args, 1) {
        Ok(v) => v,
        Err(e) => return WebReturnType::error(e),
    };
    if let Err(reason) =
        crate::sagas::delete_tab::run(state, ws_id.clone(), tab_id.clone()).await
    {
        return WebReturnType::error(reason);
    }
    let rtn = CloseTabRtnType {
        closewindow: false,
        newactivetabid: String::new(),
    };
    let mut updates = vec![MuxObjUpdate {
        updatetype: "delete".into(),
        otype: OTYPE_TAB.to_string(),
        oid: tab_id.clone(),
        obj: None,
    }];
    if let Ok(ws) = store.must_get::<Workspace>(&ws_id) {
        updates.push(MuxObjUpdate {
            updatetype: "update".into(),
            otype: OTYPE_WORKSPACE.to_string(),
            oid: ws_id.clone(),
            obj: Some(mux_obj_to_value(&ws)),
        });
    }
    WebReturnType::success_data_updates(
        serde_json::to_value(&rtn).unwrap_or_default(),
        updates,
    )
}

// Phase E.5.3 — UpdateTabIds migrated to ReorderTabsBulk
// through the reducer. The legacy `pinned_tab_ids` arg is
// ignored: pinning was a Waveterm feature removed from
// AgentMux. Bootstrap merged any legacy `pinnedtabids` into
// the reducer's `tab_ids`. The subscriber's
// `apply_tabs_reordered_bulk` rewrites `Workspace.tabids`
// and drains any leftover `Workspace.pinnedtabids` so the
// UI's `[...pinnedtabids, ...tabids]` combine never
// double-counts a tab once a workspace's tabs are
// reordered through the reducer.
pub(crate) async fn handle_update_tab_ids(state: &AppState, call: &WebCallType) -> WebReturnType {
    let store = &state.mstore;
    let args = &call.args;
    let ws_id: String = match service::get_arg(args, 0) {
        Ok(v) => v,
        Err(e) => return WebReturnType::error(e),
    };
    let tab_ids: Vec<String> = match service::get_arg(args, 1) {
        Ok(v) => v,
        Err(e) => return WebReturnType::error(e),
    };
    // args[2] (pinned_tab_ids) intentionally ignored.
    let events = dispatch_to_reducer(
        state,
        agentmux_common::ipc::Command::ReorderTabsBulk {
            workspace_id: ws_id.clone(),
            tab_ids,
        },
    )
    .await;
    if let Some(err_msg) = events.iter().find_map(|e| match e {
        agentmux_common::ipc::Event::Error { message, .. } => Some(message.clone()),
        _ => None,
    }) {
        return WebReturnType::error(err_msg);
    }
    for ev in &events {
        if let Err(e) = crate::persist_subscriber::apply_event_to_mstore(ev, store) {
            return WebReturnType::error(format!(
                "UpdateTabIds: SQLite write failed: {}",
                e
            ));
        }
    }
    publish_events(state, &events);
    if let Ok(updated_ws) = store.must_get::<Workspace>(&ws_id) {
        let update = MuxObjUpdate {
            updatetype: "update".into(),
            otype: OTYPE_WORKSPACE.to_string(),
            oid: ws_id.clone(),
            obj: Some(mux_obj_to_value(&updated_ws)),
        };
        return WebReturnType::success_with_updates(vec![update]);
    }
    WebReturnType::success_empty()
}

// Phase E.2c.3b — ReorderTab dispatches through the reducer.
// Forward+compensate isn't useful here (reorder is its own
// inverse), so on SQLite apply failure we just surface the
// error and the reducer state ends up ahead of disk for the
// remainder of the session — converges back at next restart
// via bootstrap.
pub(crate) async fn handle_reorder_tab(state: &AppState, call: &WebCallType) -> WebReturnType {
    let store = &state.mstore;
    let args = &call.args;
    let ws_id: String = match service::get_arg(args, 0) {
        Ok(v) => v,
        Err(e) => return WebReturnType::error(e),
    };
    let tab_id: String = match service::get_arg(args, 1) {
        Ok(v) => v,
        Err(e) => return WebReturnType::error(e),
    };
    let new_index: usize = match service::get_arg(args, 2) {
        Ok(v) => v,
        Err(e) => return WebReturnType::error(e),
    };
    tracing::info!(ws_id = %ws_id, tab_id = %tab_id, new_index = %new_index, "[dnd:svc] ReorderTab");
    // Clamp to u32::MAX rather than truncating via `as u32`.
    // The reducer further clamps to `tab_ids.len() - 1` so an
    // absurd usize ends up at the last position — matching
    // the prior `wcore::reorder_tab` behaviour where any
    // out-of-range usize clamped to the end. (codex P3 #617.)
    let new_index_u32 = u32::try_from(new_index).unwrap_or(u32::MAX);
    let events = dispatch_to_reducer(
        state,
        agentmux_common::ipc::Command::ReorderTab {
            workspace_id: ws_id.clone(),
            tab_id: tab_id.clone(),
            new_index: new_index_u32,
        },
    )
    .await;
    // Surface reducer Error events.
    if let Some(err_msg) = events.iter().find_map(|e| match e {
        agentmux_common::ipc::Event::Error { message, .. } => Some(message.clone()),
        _ => None,
    }) {
        return WebReturnType::error(err_msg);
    }
    let mut apply_err: Option<String> = None;
    for ev in &events {
        if let Err(e) = crate::persist_subscriber::apply_event_to_mstore(ev, store) {
            apply_err = Some(e.to_string());
            break;
        }
    }
    if let Some(err) = apply_err {
        return WebReturnType::error(format!("ReorderTab: SQLite write failed: {}", err));
    }
    publish_events(state, &events);
    if let Ok(ws) = store.must_get::<Workspace>(&ws_id) {
        let update = MuxObjUpdate {
            updatetype: "update".into(),
            otype: OTYPE_WORKSPACE.to_string(),
            oid: ws_id.clone(),
            obj: Some(mux_obj_to_value(&ws)),
        };
        WebReturnType::success_with_updates(vec![update])
    } else {
        WebReturnType::success_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn set_active_tab_is_logged_only_past_the_threshold() {
        assert!(!is_slow_set_active_tab(Duration::from_millis(0)));
        assert!(!is_slow_set_active_tab(Duration::from_millis(200)));
        assert!(is_slow_set_active_tab(Duration::from_millis(201)));
        assert!(is_slow_set_active_tab(Duration::from_secs(3)));
    }
}
