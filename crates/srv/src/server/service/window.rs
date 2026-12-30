// Copyright 2025-2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! `window` service handler (GetWindow, CreateWindow, CloseWindow, …).
//!
//! The dispatcher below just routes each method to its handler; the
//! handler bodies live in sibling modules:
//! * [`super::window_query`] — `GetWindow` / `FindWindowByLabel`.
//! * [`super::window_create`] — `CreateWindow`.
//! * [`super::window_close`] — `CloseWindow`.
//! * [`super::window_mutate`] — `SwitchWorkspace` / `SetWindowPosAndSize` /
//!   `SetWindowOpacity` / `SetWindowTopology`.

use crate::backend::service::{WebCallType, WebReturnType};

use super::super::AppState;
use super::window_close::handle_close_window;
use super::window_create::handle_create_window;
use super::window_mutate::{
    handle_set_window_opacity, handle_set_window_pos_and_size, handle_set_window_topology,
    handle_switch_workspace,
};
use super::window_query::{handle_find_window_by_label, handle_get_window};

pub(super) async fn handle_window_service(state: &AppState, call: &WebCallType) -> WebReturnType {
    match call.method.as_str() {
        "GetWindow" => handle_get_window(state, call).await,
        "FindWindowByLabel" => handle_find_window_by_label(state, call).await,
        "CreateWindow" => handle_create_window(state, call).await,
        "CloseWindow" => handle_close_window(state, call).await,
        // OS-shutdown flush (SPEC_CONTINUOUS_SESSION_PERSISTENCE_2026_09_08
        // Phase 0). Snapshot-only: never tears the workspace down, because
        // the OS is about to reclaim everything and delete_workspace's
        // per-shell grace does not fit the shutdown budget.
        "SaveSessionSnapshot" => {
            super::session_restore::handle_save_session_snapshot(state, call).await
        }
        // The windows a restore rebuilt beside the main one, for the main
        // window to open (`session_windows`).
        "TakeRestoredWindows" => super::session_windows::handle_take_restored_windows(state, call),
        // Closed windows of the open workspace (`session_closed`), for the
        // status bar panel: list, reopen and delete one, delete an open one,
        // and the agents a close would stop.
        "ListClosedWindows" => super::session_closed::handle_list_closed_windows(state, call),
        "TakeClosedWindow" => super::session_closed::handle_take_closed_window(state, call).await,
        "ReleaseClosedWindow" => super::session_closed::handle_release_closed_window(call),
        "DeleteClosedWindow" => super::session_closed::handle_delete_closed_window(state, call).await,
        "DiscardWorkspaceOnClose" => super::session_closed::handle_discard_workspace_on_close(state, call),
        "WindowAgents" => super::session_closed::handle_window_agents(state, call),
        // The order the windows are listed in, kept for good (`session_slots`).
        "PlaceWindowSlots" => super::session_slots::handle_place_window_slots(state, call),
        "SwitchWorkspace" => handle_switch_workspace(state, call).await,
        "SetWindowPosAndSize" => handle_set_window_pos_and_size(state, call).await,
        "SetWindowOpacity" => handle_set_window_opacity(state, call).await,
        "SetWindowTopology" => handle_set_window_topology(state, call).await,
        "MarkWindowOpen" => super::window_inherit::handle_mark_window_open(state, call).await,
        "InheritWindowAppearance" => {
            super::window_inherit::handle_inherit_window_appearance(state, call).await
        }
        _ => WebReturnType::error(format!("unknown window method: {}", call.method)),
    }
}
