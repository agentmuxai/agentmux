// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The tmux sessions AgentMux mirrors now (`tmux:control`): attaching one starts a control
//! channel (`tmux_control::global_manager`) and a mirror of it into the tabs of a workspace;
//! detaching ends both and leaves the session running in tmux.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

use super::tmux_host::TmuxHost;
use crate::backend::tmux_control::MirrorHost;
use super::AppState;
use crate::backend::rpc::engine::WshRpcEngine;
use crate::backend::rpc_types::{
    TmuxSessionInfo, TmuxSessionReq, TmuxSessionResult, TmuxSessionsReq, TmuxSessionsResult, COMMAND_TMUX_ATTACH,
    COMMAND_TMUX_DETACH, COMMAND_TMUX_SESSIONS, COMMAND_TMUX_WINDOW, TmuxWindowReq, TmuxWindowResult,
};
use crate::backend::tmux_control::{
    connector, global_manager, spawn_mirror, EndReason, MirrorCommand, MirrorHandle, SessionConfig, SessionKey, WindowId,
};

#[derive(Default)]
struct Registry {
    /// Each mirror with the number of its attach, so the end of an old one never removes a newer one.
    attached: HashMap<SessionKey, (u64, MirrorHandle)>,
    /// Why the last mirror of a session ended on its own, until it is attached again.
    ended: HashMap<SessionKey, String>,
}

fn registry() -> &'static Mutex<Registry> {
    static REGISTRY: OnceLock<Mutex<Registry>> = OnceLock::new();
    REGISTRY.get_or_init(Mutex::default)
}

/// The number of the next attach.
static ATTACHES: AtomicU64 = AtomicU64::new(1);

fn lock() -> std::sync::MutexGuard<'static, Registry> {
    registry().lock().unwrap_or_else(|e| e.into_inner())
}

fn tmux_path(state: &AppState, connection: &str) -> Option<String> {
    let full = state.config_watcher.get_full_config();
    crate::backend::tmux::path_override(Some(full.as_ref()), connection)
}

fn require_enabled(state: &AppState) -> Result<(), String> {
    let full = state.config_watcher.get_full_config();
    if crate::backend::tmux::control_enabled(Some(full.as_ref())) {
        return Ok(());
    }
    Err("tmux sessions are not mirrored: turn on tmux:control in the settings".to_string())
}

fn say(reason: &EndReason) -> Option<String> {
    match reason {
        EndReason::Detached => None,
        EndReason::Exit(why) => Some(why.clone().unwrap_or_else(|| "the tmux session ended".to_string())),
        EndReason::Failed(why) => Some(why.clone()),
        EndReason::Abandoned => Some("the connection to tmux was given up".to_string()),
    }
}

pub(crate) fn register(engine: &Arc<WshRpcEngine>, state: &AppState) {
    let app = state.clone();
    engine.register_typed(COMMAND_TMUX_SESSIONS, move |req: TmuxSessionsReq, _ctx| {
        let app = app.clone();
        async move { sessions(&app, req).await }
    });
    let app = state.clone();
    engine.register_typed(COMMAND_TMUX_ATTACH, move |req: TmuxSessionReq, _ctx| {
        let app = app.clone();
        async move { attach(&app, req).await }
    });
    engine.register_typed(COMMAND_TMUX_DETACH, |req: TmuxSessionReq, _ctx| async move { Ok(detach(req)) });
    engine.register_typed(COMMAND_TMUX_WINDOW, |req: TmuxWindowReq, _ctx| async move { window(req) });
}

/// `tmux.sessions`: what the connection's tmux holds, and which of it is mirrored.
pub(crate) async fn sessions(state: &AppState, req: TmuxSessionsReq) -> Result<TmuxSessionsResult, String> {
    require_enabled(state)?;
    let path = tmux_path(state, &req.connection);
    let probe = crate::backend::tmux::probe_cached(&req.connection, path.as_deref())
        .await
        .map_err(|e| e.to_string())?;
    let listed = probe
        .run_on(None, &["list-sessions", "-F", "#{session_windows} #{session_name}"])
        .await
        .map_err(|e| e.to_string())?;
    // A host with tmux but no server running has no sessions: tmux exits with an error then.
    let text = if listed.success() { listed.stdout_lossy() } else { String::new() };
    let state_of = lock();
    let sessions = text
        .lines()
        .filter_map(|line| {
            let (windows, name) = line.split_once(' ')?;
            let key = SessionKey::new(req.connection.clone(), name);
            Some(TmuxSessionInfo {
                name: name.to_string(),
                windows: windows.parse().unwrap_or(0),
                attached: state_of.attached.contains_key(&key),
                ended: state_of.ended.get(&key).cloned(),
            })
        })
        .collect();
    Ok(TmuxSessionsResult { sessions })
}

/// `tmux.attach`: the session's windows become tabs of `workspace_id`.
pub(crate) async fn attach(state: &AppState, req: TmuxSessionReq) -> Result<TmuxSessionResult, String> {
    require_enabled(state)?;
    if req.workspace_id.is_empty() {
        return Err("tmux.attach needs the workspace the tabs go to".to_string());
    }
    // A mirror whose workspace is gone would run with no tabs and still count as attached.
    if !state.srv_state.lock().await.workspaces.contains_key(&req.workspace_id) {
        return Err(format!("the workspace {} was not found", req.workspace_id));
    }
    let key = SessionKey::new(req.connection.clone(), req.session.clone());
    if lock().attached.contains_key(&key) {
        return Ok(TmuxSessionResult { changed: false });
    }
    let path = tmux_path(state, &req.connection);
    let connect = connector(req.connection.clone(), None, req.session.clone(), path);
    let (handle, events) = global_manager()
        .attach(key.clone(), connect, SessionConfig::default())
        .map_err(|_| format!("the tmux session {} is already attached", req.session))?;
    let host = Arc::new(TmuxHost::new(state.clone(), req.workspace_id));
    let (mirror, task) = spawn_mirror(host, key.clone(), handle, events);
    let attach_number = ATTACHES.fetch_add(1, Ordering::Relaxed);
    {
        let mut registry = lock();
        registry.ended.remove(&key);
        registry.attached.insert(key.clone(), (attach_number, mirror));
    }
    tokio::spawn(async move {
        let reason = task.await.unwrap_or(EndReason::Abandoned);
        let mut registry = lock();
        // Only this attach's own entry: a detach took it already, and a new attach may hold the key.
        if registry.attached.get(&key).is_some_and(|(n, _)| *n == attach_number) {
            registry.attached.remove(&key);
        } else if registry.attached.contains_key(&key) {
            return;
        }
        match say(&reason) {
            Some(why) => {
                tracing::info!(session = %key.session, "tmux mirror ended: {why}");
                registry.ended.insert(key, why);
            }
            None => {
                registry.ended.remove(&key);
            }
        }
    });
    Ok(TmuxSessionResult { changed: true })
}

/// `tmux.detach`: stops mirroring; the session keeps running. It works with `tmux:control` off too, so
/// a mirror can be stopped after the setting is turned off. The key is free at once: the mirror takes
/// its tabs away in the background, and an attach right after is a new mirror.
pub(crate) fn detach(req: TmuxSessionReq) -> TmuxSessionResult {
    let key = SessionKey::new(req.connection, req.session);
    let was = lock().attached.remove(&key).is_some();
    global_manager().detach(&key);
    TmuxSessionResult { changed: was }
}

/// How long after srv starts the stale mirrored tabs are looked for (the reducer is filled by then).
const SWEEP_DELAY: std::time::Duration = std::time::Duration::from_secs(15);

/// A mirror lives in srv's memory only, so the tabs of one that was running when srv stopped have nothing
/// driving them after a restart: their panes would show what they last held and take no input. Once, shortly
/// after srv starts, those tabs are removed; attaching the session again makes them anew.
pub(crate) fn install(state: &AppState) {
    let state = state.clone();
    tokio::spawn(async move {
        tokio::time::sleep(SWEEP_DELAY).await;
        let removed = sweep_stale_tabs(&state).await;
        if removed > 0 {
            tracing::info!(removed, "tmux: removed tabs of mirrors that were not running");
        }
    });
}

/// Removes every tab that names a tmux session no live mirror holds. Returns how many went.
pub(crate) async fn sweep_stale_tabs(state: &AppState) -> usize {
    let tabs: Vec<(String, String)> = {
        let s = state.srv_state.lock().await;
        s.workspaces
            .iter()
            .flat_map(|(workspace_id, workspace)| workspace.tab_ids.iter().map(move |tab| (workspace_id.clone(), tab.clone())))
            .collect()
    };
    let mut removed = 0;
    for (workspace_id, tab_id) in tabs {
        let Some(tab) = state.mstore.get::<crate::backend::obj::Tab>(&tab_id).ok().flatten() else {
            continue;
        };
        let text = |key: &str| tab.meta.get(key).and_then(|v| v.as_str()).unwrap_or("").to_string();
        let session = text("tmux:session");
        if session.is_empty() {
            continue;
        }
        let connection = match text("tmux:conn") {
            c if c.is_empty() => "local".to_string(),
            c => c,
        };
        if lock().attached.contains_key(&SessionKey::new(connection, session)) {
            continue;
        }
        let host = TmuxHost::new(state.clone(), workspace_id);
        match host.delete_tab(tab_id.clone()).await {
            Ok(()) => removed += 1,
            Err(error) => tracing::warn!(%tab_id, "tmux: could not remove a stale tab: {error}"),
        }
    }
    removed
}

/// The views a mirrored tab does not take: the browser, an agent and a widget. It holds the terminals of
/// its tmux session, and what the person adds to it would go when the window goes.
fn refused_view(view: &str) -> bool {
    matches!(view, "browser" | "agent") || view.starts_with("ext:")
}

/// Refuses a new pane of a view a mirrored tab does not take. A tab is mirrored when its meta names its
/// tmux session.
pub(crate) fn refuse_new_pane(state: &AppState, tab_id: &str, meta: &serde_json::Value) -> Result<(), String> {
    let view = meta.get("view").and_then(|v| v.as_str()).unwrap_or("");
    if !refused_view(view) {
        return Ok(());
    }
    let mirrored = state
        .mstore
        .get::<crate::backend::obj::Tab>(tab_id)
        .ok()
        .flatten()
        .is_some_and(|tab| tab.meta.get("tmux:session").and_then(|v| v.as_str()).is_some_and(|s| !s.is_empty()));
    if mirrored {
        return Err("this tab shows a tmux session: open the pane in another tab".to_string());
    }
    Ok(())
}

/// Refuses to move pane `block_id` into a mirrored tab where a new one of its view would be refused: a stale
/// mirrored tab is deleted whole at the next start, and a pane moved into it would go with it.
pub(crate) fn refuse_moved_pane(state: &AppState, tab_id: &str, block_id: &str) -> Result<(), String> {
    let Ok(Some(block)) = state.mstore.get::<crate::backend::obj::Block>(block_id) else { return Ok(()) };
    refuse_new_pane(state, tab_id, &serde_json::to_value(&block.meta).unwrap_or_default())
}

/// `tmux.window`: hide a mirrored window's tab (the window keeps running) or kill the window in tmux.
pub(crate) fn window(req: TmuxWindowReq) -> Result<TmuxWindowResult, String> {
    let id: WindowId = req.window.parse().map_err(|_| format!("{:?} is not a tmux window id", req.window))?;
    let choice = match req.action.as_str() {
        "hide" => MirrorCommand::HideWindow(id),
        "kill" => MirrorCommand::KillWindow(id),
        "resize" => match (req.cols, req.rows) {
            (Some(cols), Some(rows)) if (1..=1000).contains(&cols) && (1..=1000).contains(&rows) => {
                MirrorCommand::ResizeWindow { window: id, cols, rows }
            }
            _ => return Err("tmux.window: resize needs cols and rows from 1 to 1000".to_string()),
        },
        other => return Err(format!("tmux.window: {other:?} is not hide, kill or resize")),
    };
    Ok(TmuxWindowResult { sent: command(&req.connection, &req.session, choice) })
}

/// What the person did to a window's tab (hide it, bring it back, end the window, size it).
pub(crate) fn command(connection: &str, session: &str, command: MirrorCommand) -> bool {
    let key = SessionKey::new(connection, session);
    match lock().attached.get(&key) {
        Some((_, mirror)) => {
            mirror.send(command);
            true
        }
        None => false,
    }
}
