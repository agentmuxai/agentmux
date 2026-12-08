// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The tmux sessions AgentMux mirrors now (`tmux:control`): attaching one starts a control
//! channel (`tmux_control::global_manager`) and a mirror of it into the tabs of a workspace;
//! detaching ends both and leaves the session running in tmux.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, OnceLock};

use super::tmux_host::TmuxHost;
use super::AppState;
use crate::backend::rpc::engine::WshRpcEngine;
use crate::backend::rpc_types::{
    TmuxSessionInfo, TmuxSessionReq, TmuxSessionResult, TmuxSessionsReq, TmuxSessionsResult, COMMAND_TMUX_ATTACH,
    COMMAND_TMUX_DETACH, COMMAND_TMUX_SESSIONS,
};
use crate::backend::tmux_control::{
    connector, global_manager, spawn_mirror, EndReason, MirrorCommand, MirrorHandle, SessionConfig, SessionKey,
};

#[derive(Default)]
struct Registry {
    attached: HashMap<SessionKey, MirrorHandle>,
    /// Why the last mirror of a session ended on its own, until it is attached again.
    ended: HashMap<SessionKey, String>,
}

fn registry() -> &'static Mutex<Registry> {
    static REGISTRY: OnceLock<Mutex<Registry>> = OnceLock::new();
    REGISTRY.get_or_init(Mutex::default)
}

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
    {
        let mut registry = lock();
        registry.ended.remove(&key);
        registry.attached.insert(key.clone(), mirror);
    }
    tokio::spawn(async move {
        let reason = task.await.unwrap_or(EndReason::Abandoned);
        let mut registry = lock();
        registry.attached.remove(&key);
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

/// `tmux.detach`: stops mirroring; the session keeps running.
pub(crate) fn detach(req: TmuxSessionReq) -> TmuxSessionResult {
    let key = SessionKey::new(req.connection, req.session);
    let was = lock().attached.contains_key(&key);
    global_manager().detach(&key);
    TmuxSessionResult { changed: was }
}

/// What the person did to a window's tab (hide it, bring it back, end the window, size it).
pub(crate) fn command(connection: &str, session: &str, command: MirrorCommand) -> bool {
    let key = SessionKey::new(connection, session);
    match lock().attached.get(&key) {
        Some(mirror) => {
            mirror.send(command);
            true
        }
        None => false,
    }
}
