// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Wire types of the tmux mirror commands (`tmux.sessions`, `tmux.attach`, `tmux.detach`), behind
//! the `tmux:control` setting.

use serde::{Deserialize, Serialize};

/// Request for `tmux.sessions`: the sessions of one connection's default tmux server.
#[derive(Debug, Clone, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
#[serde(rename_all = "camelCase")]
pub struct TmuxSessionsReq {
    /// `local`, `wsl://<distro>`, or an ssh destination.
    pub connection: String,
}

/// One session of `tmux.sessions`.
#[derive(Debug, Clone, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
#[serde(rename_all = "camelCase")]
pub struct TmuxSessionInfo {
    pub name: String,
    pub windows: u32,
    /// AgentMux is mirroring it now.
    pub attached: bool,
    /// Why the last mirror of it ended, when it ended on its own (the session was killed, tmux is
    /// missing, the link gave up).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub ended: Option<String>,
}

/// Response of `tmux.sessions`.
#[derive(Debug, Clone, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct TmuxSessionsResult {
    pub sessions: Vec<TmuxSessionInfo>,
}

/// Request for `tmux.attach` and `tmux.detach`.
#[derive(Debug, Clone, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
#[serde(rename_all = "camelCase")]
pub struct TmuxSessionReq {
    pub connection: String,
    pub session: String,
    /// `tmux.attach`: the workspace the session's windows become tabs of.
    #[serde(default)]
    pub workspace_id: String,
}

/// Response of `tmux.attach` and `tmux.detach`.
#[derive(Debug, Clone, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct TmuxSessionResult {
    /// What it did: attached a session that was not, or detached one that was.
    pub changed: bool,
}

/// Request for `tmux.window`: what the person chose for one window of a mirrored session.
#[derive(Debug, Clone, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
#[serde(rename_all = "camelCase")]
pub struct TmuxWindowReq {
    pub connection: String,
    pub session: String,
    /// The tmux window id as the tab's meta holds it (`@2`).
    pub window: String,
    /// `hide`: the tab goes and the window keeps running in tmux. `kill`: the window ends in tmux and
    /// its tab goes with it. `resize`: the window takes `cols` by `rows` cells, as the tab's area gives them.
    pub action: String,
    /// The window's size in cells, for `resize`.
    #[serde(default)]
    #[ts(optional)]
    pub cols: Option<u32>,
    #[serde(default)]
    #[ts(optional)]
    pub rows: Option<u32>,
}

/// Response of `tmux.window`.
#[derive(Debug, Clone, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct TmuxWindowResult {
    /// The session is mirrored, so the choice reached its mirror.
    pub sent: bool,
}
