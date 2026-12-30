// Copyright 2025-2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! `window` service handler — `CloseWindow`. Split out of `window.rs`;
//! see that file's dispatcher for the full method list.

use crate::backend::obj::*;
use crate::backend::service::{self, WebCallType, WebReturnType};

use super::super::AppState;
use super::reducer_helpers::{dispatch_to_reducer, publish_events};

// Phase E.5.8 — CloseWindow migrated through the reducer.
// Sequence:
//   1. Look up the window's workspace, and where the window is.
//   2. Dispatch Command::CloseWindowInternal — emits
//      SrvWindowClosed; subscriber prunes Client.windowids.
//   3. If no other window points at the same workspace (the window's
//      contents), keep it (`session_closed::keep_workspace`: its agents
//      stop, its tabs and panes stay, and the window stays in the open
//      workspace as a closed window), or delete it when the window was
//      removed from the workspace.
// Closing is not deleting: SPEC_WORKSPACES_2026_10_23.md §2, §5.
pub(crate) async fn handle_close_window(state: &AppState, call: &WebCallType) -> WebReturnType {
    let window_id: String = match service::get_arg(&call.args, 0) {
        Ok(v) => v,
        Err(e) => return WebReturnType::error(e),
    };
    // Whether AgentMux stays running after this close, by the host's word; `false` when the caller doesn't say.
    let stays_running: bool = service::get_optional_arg(&call.args, 1).ok().flatten().unwrap_or(false);
    // Detached: the host waits only 2 s, and when it hangs up this handler is dropped at whatever it is waiting on.
    // A close cut there left the window's row behind, to open at the next start.
    let st = state.clone();
    crate::sagas::agent_teardown::detached(async move { close_window(&st, window_id, stays_running).await })
        .await
        .unwrap_or_else(|| WebReturnType::error("CloseWindow: the close task panicked".to_string()))
}

/// [`handle_close_window`], once it can't be cut short.
async fn close_window(state: &AppState, window_id: String, stays_running: bool) -> WebReturnType {
    let store = &state.mstore;
    // Read before the close: the row is gone by then.
    let (ws_id, mut closing) = match closing_window(store, &window_id) {
        Ok(found) => found,
        Err(e) => return WebReturnType::error(format!("CloseWindow: window lookup failed: {}", e)),
    };
    closing.stays_running = stays_running;
    let close_events = dispatch_to_reducer(
        state,
        agentmux_common::ipc::Command::CloseWindowInternal { window_id: window_id.clone() },
    )
    .await;
    if let Some(err_msg) = reducer_rejection(&close_events) {
        return WebReturnType::error(err_msg);
    }
    if close_events.is_empty() {
        return close_unknown_window(state, &window_id, ws_id, closing).await;
    }
    for ev in &close_events {
        if let Err(e) = crate::persist_subscriber::apply_event_to_mstore(ev, store) {
            return WebReturnType::error(format!("CloseWindow: SQLite write failed: {}", e));
        }
    }
    publish_events(state, &close_events);
    if let Some(ws_id) = &ws_id {
        unfloat_if_no_floater(store, ws_id);
    }
    // Step 2: the workspace, if no other window points at it. The reducer keeps state.windows updated.
    if let Some(ws_id) = ws_id {
        let any_other_window = {
            let s = state.srv_state.lock().await;
            s.windows.values().any(|w| w.workspace_id == ws_id)
        };
        if !any_other_window {
            close_unshown_workspace(state, &window_id, ws_id, closing).await;
        }
    }
    // The subscriber already pruned Client.windowids and the Window row.
    WebReturnType::success_empty()
}

/// The window's workspace, and its name, appearance and placement, which the session record and the
/// closed-window list keep. `None` and a default when the window has no row.
fn closing_window(
    store: &crate::backend::storage::store::Store,
    window_id: &str,
) -> Result<(Option<String>, ClosingWindow), String> {
    match store.get::<Window>(window_id) {
        Ok(Some(w)) => Ok((
            Some(w.workspaceid.clone()),
            ClosingWindow {
                name: super::session_windows::saved_name(store, &w),
                appearance: super::session_windows::saved_appearance(store, &w),
                placement: super::session_closed::placement_of(store, &w),
                floating: super::session_windows::is_floating_window(store, &w),
                stays_running: false,
            },
        )),
        Ok(None) => Ok((None, ClosingWindow::default())),
        Err(e) => Err(e.to_string()),
    }
}

/// The message of the first `Error` event, if the reducer rejected the command.
fn reducer_rejection(events: &[agentmux_common::ipc::Event]) -> Option<String> {
    events.iter().find_map(|e| match e {
        agentmux_common::ipc::Event::Error { message, .. } => Some(message.clone()),
        _ => None,
    })
}

/// The reducer's `CloseWindowInternal` is a silent no-op on ids it never knew (#2051), and the store prune
/// only runs off the `SrvWindowClosed` event it would have emitted. Without this a window the reducer
/// never knew (bootstrap skipped it, or the state and the store diverged) would return 200 while its
/// `Client.windowids` entry and Window row survive. Prune the store directly and warn; a window gone from
/// both sides stays a clean idempotent success.
async fn close_unknown_window(
    state: &AppState,
    window_id: &str,
    ws_id: Option<String>,
    closing: ClosingWindow,
) -> WebReturnType {
    let store = &state.mstore;
    let had_row = ws_id.is_some();
    let had_client_entry = store
        .get_all::<Client>()
        .ok()
        .and_then(|cs| cs.into_iter().next())
        .map(|c| c.windowids.iter().any(|id| id == window_id))
        .unwrap_or(false);
    if !had_row && !had_client_entry {
        return WebReturnType::success_empty();
    }
    tracing::warn!(
        window_id = %window_id,
        had_row,
        had_client_entry,
        "CloseWindow: window unknown to the reducer but still present in the \
         store — pruning defensively (#2051)"
    );
    if let Err(e) = crate::persist_subscriber::apply_srv_window_closed(store, window_id) {
        return WebReturnType::error(format!("CloseWindow: divergence prune failed: {}", e));
    }
    // The same guarded cascade, judged from the store. This window's own row is already deleted, so any
    // remaining reference means the workspace is shared. On a read error keep it: losing user tabs is worse
    // than leaking an empty workspace row.
    if let Some(ws_id) = ws_id {
        unfloat_if_no_floater(store, &ws_id);
        let any_other_window = store
            .get_all::<Window>()
            .map(|ws| ws.iter().any(|w| w.workspaceid == ws_id))
            .unwrap_or(true);
        if !any_other_window {
            close_unshown_workspace(state, window_id, ws_id, closing).await;
        }
    }
    WebReturnType::success_empty()
}

/// What a session record and the closed windows keep of a closing window,
/// read before its row is pruned.
#[derive(Default)]
struct ClosingWindow {
    name: Option<String>,
    appearance: serde_json::Map<String, serde_json::Value>,
    placement: serde_json::Value,
    /// A floating pane's window (`session_windows::is_floating_window`).
    floating: bool,
    /// AgentMux goes on after this close (the host's word).
    stays_running: bool,
}

/// `ws_id` lost its last window (`window_id`, now closed).
///
/// The close that leaves no main window listed (a floating pane's is not one) saves
/// the session record (restore-on-relaunch,
/// SPEC_SESSION_RESTORE_AND_SAVED_LAYOUTS_2026_08_13 Feature 1), naming the
/// kept contents, so the next launch reopens them and rebuilds them from the
/// record only if they are gone. Asked after this close's own prune and read
/// fresh: of two concurrent closes that end a session, one sees none left. Not
/// asked for workspace sharing, which is true of nearly every close.
///
/// The contents are then kept (`session_closed::keep_workspace`), as a closed
/// window unless this close ended the session, or deleted when the window was
/// removed from the workspace (`DiscardWorkspaceOnClose`), which saves no
/// record of it.
///
/// Where the host stays running after its windows, the close that saves the
/// record ends no agent: the record names the window's agents, they are parked,
/// and the next window puts them back.
async fn close_unshown_workspace(state: &AppState, window_id: &str, ws_id: String, closing: ClosingWindow) {
    let store = &state.mstore;
    let discard = super::session_closed::take_discard(window_id);
    let will_empty_windowids = store
        .get_all::<Client>()
        .ok()
        .and_then(|cs| cs.into_iter().next())
        .map(|c| c.windowids.is_empty())
        .unwrap_or(false);
    // The session is the main windows'. A floating pane's close saves nothing, and its row, still listed, does not
    // keep a main window's close from being the last one.
    let ends_session = !closing.floating && !super::session_windows::lists_a_main_window(store);
    // Where AgentMux goes on without this window, so do its agents. The close lock is taken before the record that
    // names them is written, so a restore that reads it waits until they are parked.
    let returns = ends_session && !discard && closing.stays_running && !super::session_closed::quit_under_way(store);
    let returning = match returns {
        true => Some(crate::sagas::close_pane::workspace_close_lock(&ws_id).await),
        false => None,
    };
    let mut to_park = if returns { store_block_ids(store, &ws_id) } else { Vec::new() };
    to_park.retain(|b| crate::sagas::park_agents::keeps_block(state, b));
    // Best-effort: a failure here must never block the close itself.
    if ends_session && !discard {
        super::session_windows::save_on_last_close(store, &ws_id, closing.name.as_deref(), &closing.appearance, &to_park);
    }
    if discard {
        tracing::info!(workspace_id = %ws_id, "CloseWindow: removed from the workspace; deleting its contents");
        super::session_closed::forget(store, &ws_id);
        close_workspace(state, ws_id).await;
    } else {
        // Unlisted: the close that saves the session, so its window is not also a closed one; and, where AgentMux ends
        // with its windows, the close that leaves none listed at all, which a floating pane's can be. An unlisted
        // window's agents stop, unless the session's window is one the next window brings back.
        let unlisted = ends_session || (will_empty_windowids && !closing.stays_running);
        super::session_closed::keep_workspace(state, ws_id, closing.placement, unlisted, None, returning).await;
    }
}

/// Delete a window's contents no window shows, every agent in it closed
/// gracefully first (`agent_teardown`, `Policy::close()`): a window removed
/// from the workspace, open or closed, or one with nothing to keep.
///
/// Detached (`agent_teardown::detached`): the host waits only 2 s for
/// `CloseWindow`, less than a graceful close takes, and when it hangs up
/// this handler is dropped. The close still finishes, and on app exit srv
/// waits for it.
///
/// A workspace the reducer tracks goes through the `delete_workspace` saga
/// (reducer and store stay consistent, durable provenance). One it never
/// knew — the usual case when its window diverged too (#2051) — would make
/// the saga's reducer dispatch error out, so its agents are closed here, the
/// store cascades directly, and each block's close is finished as the saga
/// would (`close_pane::finish_close`).
pub(crate) async fn close_workspace(state: &AppState, ws_id: String) {
    super::session_slots::forget(&state.mstore, &ws_id);
    let st = state.clone();
    let done = crate::sagas::agent_teardown::detached(async move {
        // What their agents left running goes with the panes. A quit has recorded it already, as the quit's.
        if !super::session_closed::quit_under_way(&st.mstore) {
            crate::backend::background_work::record_closing(&store_block_ids(&st.mstore, &ws_id)).await;
        }
        let reducer_knows_ws = st.srv_state.lock().await.workspaces.contains_key(&ws_id);
        let result = if reducer_knows_ws {
            crate::sagas::delete_workspace::run(&st, ws_id.clone()).await.map(|_| ())
        } else {
            let block_ids = store_block_ids(&st.mstore, &ws_id);
            crate::sagas::agent_teardown::run_many(&st, &block_ids, crate::sagas::agent_teardown::Policy::close())
                .await;
            let deleted = crate::backend::wcore::delete_workspace(&st.mstore, &ws_id).map_err(|e| e.to_string());
            for block_id in &block_ids {
                crate::sagas::close_pane::finish_close(&st, block_id).await;
            }
            deleted
        };
        if let Err(e) = result {
            tracing::warn!(workspace_id = %ws_id, reducer_knows_ws, "CloseWindow: workspace delete failed: {}", e);
        }
    })
    .await;
    if done.is_none() {
        tracing::warn!("CloseWindow: the workspace close task panicked");
    }
}

/// A workspace switch closes window `window_id` (`user_workspace_switch`):
/// the window's row goes, as `CloseWindow` drops it, and its contents stay
/// for the caller to keep. The host closes the OS window afterwards; that
/// close then finds nothing left to do. Returns the contents when no other
/// window shows them.
pub(crate) async fn detach_window(state: &AppState, window_id: &str) -> Result<Option<String>, String> {
    let store = &state.mstore;
    let Some(window) = store.get::<Window>(window_id).map_err(|e| e.to_string())? else {
        return Ok(None);
    };
    let ws_id = window.workspaceid;
    let events = dispatch_to_reducer(
        state,
        agentmux_common::ipc::Command::CloseWindowInternal { window_id: window_id.to_string() },
    )
    .await;
    if let Some(err) = reducer_rejection(&events) {
        return Err(err);
    }
    if events.is_empty() {
        // A window the reducer never knew (#2051): prune the store directly.
        crate::persist_subscriber::apply_srv_window_closed(store, window_id).map_err(|e| e.to_string())?;
    }
    for ev in &events {
        crate::persist_subscriber::apply_event_to_mstore(ev, store).map_err(|e| e.to_string())?;
    }
    publish_events(state, &events);
    let shown = store.get_all::<Window>().map(|ws| ws.iter().any(|w| w.workspaceid == ws_id)).unwrap_or(true);
    unfloat_if_no_floater(store, &ws_id);
    Ok((!shown).then_some(ws_id))
}

/// After a window of `ws_id` closed: with no floating pane's window showing it, none of its panes is a floating one,
/// and none counts toward its opener's cap, which is for those open. Asked of the windows left, not of the closed
/// one: after a crash a floating pane comes back as an ordinary window, and the old floating row is closed behind it.
fn unfloat_if_no_floater(store: &crate::backend::storage::store::Store, ws_id: &str) {
    let Ok(windows) = store.get_all::<Window>() else { return };
    if windows.iter().any(|w| w.workspaceid == ws_id && super::session_windows::is_floating_window(store, w)) {
        return;
    }
    for block in store_block_ids(store, ws_id) {
        crate::server::pane_openers::window_closed(&block);
    }
}

/// Every block in a workspace's tabs (regular and pinned), read from the store.
pub(crate) fn store_block_ids(store: &crate::backend::storage::store::Store, ws_id: &str) -> Vec<String> {
    let Ok(Some(ws)) = store.get::<Workspace>(ws_id) else { return Vec::new() };
    ws.tabids
        .iter()
        .chain(ws.pinnedtabids.iter())
        .filter_map(|tid| store.get::<Tab>(tid).ok().flatten())
        .flat_map(|t| t.blockids)
        .collect()
}

/// #2051 — `CloseWindow` divergence-path tests: the reducer's
/// `CloseWindowInternal` silently no-ops on ids it never knew, and the
/// SQLite prune normally rides the `SrvWindowClosed` event — so a window
/// present only in the store used to survive a "successful" CloseWindow
/// forever (the leak class behind the #2048 window storm). These pin the
/// handler's direct-prune fallback.
#[cfg(test)]
mod close_window_divergence_tests {
    use super::super::window::handle_window_service;
    use crate::backend::obj::{Client, Window, Workspace};
    use crate::backend::service::WebCallType;
    use crate::backend::wcore;
    use crate::server::tests::test_state;

    fn close_call(window_id: &str) -> WebCallType {
        WebCallType {
            service: "window".to_string(),
            method: "CloseWindow".to_string(),
            uicontext: None,
            args: vec![serde_json::Value::String(window_id.to_string())],
        }
    }

    fn client_has_window(state: &crate::server::AppState, window_id: &str) -> bool {
        state
            .mstore
            .get_all::<Client>()
            .unwrap()
            .into_iter()
            .next()
            .map(|c| c.windowids.iter().any(|id| id == window_id))
            .unwrap_or(false)
    }

    /// A window written straight to the store (`wcore::create_window`
    /// bypasses the reducer — exactly how bootstrap-skipped rows and
    /// pre-reducer desyncs look) must still be fully pruned by
    /// CloseWindow: success, row gone, `Client.windowids` entry gone,
    /// and its now-orphaned workspace cascade-deleted.
    #[tokio::test]
    async fn store_only_window_is_pruned_and_workspace_cascades() {
        let state = test_state();
        let win = wcore::create_window_full(&state.mstore, "").unwrap();
        assert!(client_has_window(&state, &win.oid), "precondition: windowids entry");
        assert!(
            !state.srv_state.lock().await.windows.contains_key(&win.oid),
            "precondition: reducer must NOT know this window"
        );

        let ret = handle_window_service(&state, &close_call(&win.oid)).await;
        assert!(ret.success, "divergent CloseWindow failed: {:?}", ret.error);

        assert!(
            state.mstore.get::<Window>(&win.oid).unwrap().is_none(),
            "Window row must be deleted"
        );
        assert!(
            !client_has_window(&state, &win.oid),
            "Client.windowids entry must be pruned"
        );
        assert!(
            state.mstore.get::<Workspace>(&win.workspaceid).unwrap().is_none(),
            "orphaned workspace must cascade-delete"
        );
    }

    /// A workspace still referenced by another window must survive the
    /// divergence-path cascade guard.
    #[tokio::test]
    async fn shared_workspace_survives_divergent_close() {
        let state = test_state();
        let first = wcore::create_window_full(&state.mstore, "").unwrap();
        let second =
            wcore::create_window_full(&state.mstore, &first.workspaceid).unwrap();

        let ret = handle_window_service(&state, &close_call(&first.oid)).await;
        assert!(ret.success, "divergent CloseWindow failed: {:?}", ret.error);

        assert!(
            state.mstore.get::<Workspace>(&first.workspaceid).unwrap().is_some(),
            "workspace referenced by another window must survive"
        );
        assert!(
            state.mstore.get::<Window>(&second.oid).unwrap().is_some(),
            "the other window must be untouched"
        );
    }

    /// A window gone from BOTH the reducer and the store stays a clean
    /// idempotent success — no error, no phantom prune.
    #[tokio::test]
    async fn truly_missing_window_is_an_idempotent_success() {
        let state = test_state();
        let ret = handle_window_service(&state, &close_call("no-such-window")).await;
        assert!(ret.success, "idempotent CloseWindow failed: {:?}", ret.error);
    }
}

/// `CloseWindow` on a window the reducer knows (the normal path), and on a bad argument.
#[cfg(test)]
mod close_window_known_tests {
    use super::super::window::handle_window_service;
    use super::super::window_create::handle_create_window;
    use crate::backend::obj::{Client, Window, Workspace};
    use crate::backend::service::WebCallType;
    use crate::server::tests::test_state;

    fn close_call(args: Vec<serde_json::Value>) -> WebCallType {
        WebCallType { service: "window".to_string(), method: "CloseWindow".to_string(), uicontext: None, args }
    }

    fn id_arg(id: &str) -> Vec<serde_json::Value> {
        vec![serde_json::Value::String(id.to_string())]
    }

    /// A window made through the service, so the reducer knows it, in `workspace_id` (empty for a new one).
    async fn create_window(state: &crate::server::AppState, workspace_id: &str) -> Window {
        let call = WebCallType {
            service: "window".to_string(),
            method: "CreateWindow".to_string(),
            uicontext: None,
            args: vec![serde_json::Value::Null, serde_json::Value::String(workspace_id.to_string())],
        };
        let resp = handle_create_window(state, &call).await;
        assert!(resp.success, "CreateWindow failed: {:?}", resp.error);
        let win: Window = serde_json::from_value(resp.data.unwrap()).unwrap();
        assert!(state.srv_state.lock().await.windows.contains_key(&win.oid), "precondition: reducer knows it");
        win
    }

    #[tokio::test]
    async fn a_missing_window_id_is_an_error() {
        let state = test_state();
        let ret = handle_window_service(&state, &close_call(vec![])).await;
        assert!(!ret.success);
    }

    #[tokio::test]
    async fn a_window_id_that_is_not_a_string_is_an_error() {
        let state = test_state();
        let ret = handle_window_service(&state, &close_call(vec![serde_json::json!(7)])).await;
        assert!(!ret.success);
    }

    #[tokio::test]
    async fn closing_a_known_window_prunes_its_row_and_client_entry() {
        let state = test_state();
        let win = create_window(&state, "").await;
        let ret = handle_window_service(&state, &close_call(id_arg(&win.oid))).await;
        assert!(ret.success, "CloseWindow failed: {:?}", ret.error);
        assert!(state.mstore.get::<Window>(&win.oid).unwrap().is_none());
        let client = state.mstore.get_all::<Client>().unwrap().into_iter().next().unwrap();
        assert!(!client.windowids.contains(&win.oid));
        assert!(!state.srv_state.lock().await.windows.contains_key(&win.oid), "the reducer drops it too");
    }

    #[tokio::test]
    async fn a_workspace_another_window_shows_is_kept() {
        let state = test_state();
        let first = create_window(&state, "").await;
        let second = create_window(&state, &first.workspaceid).await;
        assert_eq!(second.workspaceid, first.workspaceid, "precondition: one workspace, two windows");
        let ret = handle_window_service(&state, &close_call(id_arg(&first.oid))).await;
        assert!(ret.success, "CloseWindow failed: {:?}", ret.error);
        assert!(state.mstore.get::<Workspace>(&first.workspaceid).unwrap().is_some());
        assert!(state.mstore.get::<Window>(&second.oid).unwrap().is_some());
        assert!(state.srv_state.lock().await.windows.contains_key(&second.oid));
    }
}

/// Restore-on-relaunch snapshot-timing regression tests
/// (SPEC_SESSION_RESTORE_AND_SAVED_LAYOUTS_2026_08_13.md Feature 1).
/// Reviewer-caught bug (reagentx P1 on PR #2560): the original
/// implementation snapshotted unconditionally on every window close, so
/// closing a second, independent window AFTER the real session's window
/// would silently overwrite the correct snapshot with the second window's
/// (typically much smaller) content — since each window normally owns its
/// own 1:1 workspace, "does this close destroy its own workspace" was true
/// for nearly every close, not a useful filter. These pin the fix: the
/// snapshot now only fires on the close that actually empties
/// `Client.windowids` — the same condition the read side already requires.
#[cfg(test)]
mod snapshot_timing_tests {
    use super::super::window::handle_window_service;
    use super::super::window_create::handle_create_window;
    use crate::backend::obj::{Client, Tab, Window, Workspace};
    use crate::backend::service::WebCallType;
    use crate::server::tests::test_state;

    fn close_call(window_id: &str) -> WebCallType {
        WebCallType {
            service: "window".to_string(),
            method: "CloseWindow".to_string(),
            uicontext: None,
            args: vec![serde_json::Value::String(window_id.to_string())],
        }
    }

    async fn create_window(state: &crate::server::AppState) -> Window {
        let call = WebCallType {
            service: "window".to_string(),
            method: "CreateWindow".to_string(),
            uicontext: None,
            args: vec![serde_json::Value::Null, serde_json::Value::String(String::new())],
        };
        let resp = handle_create_window(state, &call).await;
        assert!(resp.success, "CreateWindow failed: {:?}", resp.error);
        serde_json::from_value(resp.data.unwrap()).unwrap()
    }

    fn rename_first_tab(state: &crate::server::AppState, workspace_id: &str, name: &str) {
        let ws = state.mstore.get::<Workspace>(workspace_id).unwrap().unwrap();
        let mut tab = state.mstore.get::<Tab>(&ws.tabids[0]).unwrap().unwrap();
        tab.name = name.to_string();
        state.mstore.update(&mut tab).unwrap();
    }

    fn last_session_snapshot_tab_name(state: &crate::server::AppState) -> Option<String> {
        let client = state.mstore.get_all::<Client>().unwrap().into_iter().next()?;
        let snapshot = client.meta.get("session:last_topology")?;
        snapshot["tabs"][0]["name"].as_str().map(|s| s.to_string())
    }

    /// `test_state()` seeds a "Starter workspace" bootstrap window
    /// (`wcore::ensure_initial_data`) before any test code runs — without
    /// closing it first, `Client.windowids` always has that extra entry, so
    /// `will_empty_windowids` never actually goes true in these tests no
    /// matter how many test-created windows get closed. Close it before
    /// setting up a test's own "N independent windows" scenario.
    async fn close_bootstrap_window(state: &crate::server::AppState) {
        let bootstrap_id = state
            .mstore
            .get_all::<Client>()
            .unwrap()
            .into_iter()
            .next()
            .unwrap()
            .windowids[0]
            .clone();
        let ret = handle_window_service(state, &close_call(&bootstrap_id)).await;
        assert!(ret.success, "closing bootstrap window failed: {:?}", ret.error);
    }

    /// The core fix: with two independent windows open, closing the FIRST
    /// one (the other is still open — `Client.windowids` does NOT empty)
    /// must not touch the snapshot at all. Only closing the SECOND (last)
    /// window may write one. Under the pre-fix code (unconditional
    /// snapshot-on-every-close) this test fails at the first assertion —
    /// the first close already wrote a snapshot.
    #[tokio::test]
    async fn closing_one_of_two_open_windows_does_not_touch_the_snapshot() {
        let state = test_state();
        // Closing the lone bootstrap window IS a genuine terminal close (it
        // empties `Client.windowids` on its own), so it legitimately writes
        // a snapshot of its own — capture that as the baseline rather than
        // assuming "no snapshot yet".
        close_bootstrap_window(&state).await;
        let snapshot_after_bootstrap_close = last_session_snapshot_tab_name(&state);

        let first = create_window(&state).await;
        rename_first_tab(&state, &first.workspaceid, "first-window-tab");
        let second = create_window(&state).await;
        rename_first_tab(&state, &second.workspaceid, "second-window-tab");

        // Close the FIRST window while the second is still open.
        let ret = handle_window_service(&state, &close_call(&first.oid)).await;
        assert!(ret.success, "CloseWindow failed: {:?}", ret.error);

        assert_eq!(
            last_session_snapshot_tab_name(&state),
            snapshot_after_bootstrap_close,
            "closing one of two open windows must not write a snapshot — \
             the session hasn't actually ended yet"
        );

        // Now close the SECOND (last) window — this is the real end of the
        // session, and must snapshot the second window's own content.
        let ret = handle_window_service(&state, &close_call(&second.oid)).await;
        assert!(ret.success, "CloseWindow failed: {:?}", ret.error);

        assert_eq!(
            last_session_snapshot_tab_name(&state).as_deref(),
            Some("second-window-tab"),
            "the terminal close must snapshot ITS OWN (last) window's content"
        );
    }

    /// Direct regression for the reviewer's exact scenario: close the
    /// window with the "real" session first, then a smaller second window
    /// — the smaller window's close (being the one that actually empties
    /// `Client.windowids`) legitimately becomes the final snapshot, but the
    /// key guarantee is that this reflects a real, coherent design decision
    /// (snapshot = "whatever was open at the moment of full quit") rather
    /// than an arbitrary race between two unconditional writes.
    #[tokio::test]
    async fn snapshot_reflects_whichever_close_actually_empties_windowids() {
        let state = test_state();
        // See `closing_one_of_two_open_windows_does_not_touch_the_snapshot`:
        // closing the lone bootstrap window is itself a terminal close, so
        // it writes a snapshot — capture that as the baseline.
        close_bootstrap_window(&state).await;
        let snapshot_after_bootstrap_close = last_session_snapshot_tab_name(&state);

        let main = create_window(&state).await;
        rename_first_tab(&state, &main.workspaceid, "main-session");
        let tearoff = create_window(&state).await;
        rename_first_tab(&state, &tearoff.workspaceid, "tiny-tearoff");

        // Close "main" first — does NOT empty windowids (tearoff still open).
        let ret = handle_window_service(&state, &close_call(&main.oid)).await;
        assert!(ret.success);
        assert_eq!(
            last_session_snapshot_tab_name(&state),
            snapshot_after_bootstrap_close,
            "closing main first must not snapshot — it isn't the terminal close"
        );

        // Close "tearoff" last — THIS empties windowids, so it (correctly,
        // by definition of "what was open at full quit") is what's saved.
        let ret = handle_window_service(&state, &close_call(&tearoff.oid)).await;
        assert!(ret.success);
        assert_eq!(
            last_session_snapshot_tab_name(&state).as_deref(),
            Some("tiny-tearoff")
        );
    }

    /// reagentx P1 on PR #2560 (re-review): `will_empty_windowids` used to
    /// be computed once at function entry, off a snapshot of
    /// `Client.windowids` taken BEFORE this call's own dispatch mutated
    /// anything. Under genuine concurrent overlap (two `CloseWindow` calls
    /// as part of one multi-window quit), each could read "the other
    /// window is still there" and both conclude `will_empty_windowids =
    /// false` — losing the snapshot entirely even though the user closed
    /// everything. Reading fresh, after each call's own prune has already
    /// landed, closes that gap: whichever close actually observes an empty
    /// `Client.windowids` afterward saves a snapshot, so at least one of
    /// two concurrent terminal closes always does.
    #[tokio::test]
    async fn concurrent_close_of_the_last_two_windows_still_saves_a_snapshot() {
        let state = test_state();
        close_bootstrap_window(&state).await;

        let first = create_window(&state).await;
        rename_first_tab(&state, &first.workspaceid, "first-window-tab");
        let second = create_window(&state).await;
        rename_first_tab(&state, &second.workspaceid, "second-window-tab");

        let first_call = close_call(&first.oid);
        let second_call = close_call(&second.oid);
        let (ret1, ret2) = tokio::join!(
            handle_window_service(&state, &first_call),
            handle_window_service(&state, &second_call),
        );
        assert!(ret1.success, "first concurrent close failed: {:?}", ret1.error);
        assert!(ret2.success, "second concurrent close failed: {:?}", ret2.error);

        assert!(
            last_session_snapshot_tab_name(&state).is_some(),
            "closing the last two windows concurrently must still save SOME \
             snapshot, not lose it entirely"
        );
    }
}
