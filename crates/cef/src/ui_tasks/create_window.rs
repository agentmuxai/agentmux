// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Posting the creation of a new top-level window to the CEF UI thread
//! (`CreateWindowTask`, `window.rs`).

use std::sync::Arc;

use cef::*;

use super::window::CreateWindowTask;
use crate::state::AppState;

pub fn post_create_window(
    state: &Arc<AppState>,
    url: &str,
    label: &str,
    x: i32, y: i32, w: i32, h: i32,
    frameless: bool,
) {
    post_create_window_with(state, url, label, (x, y, w, h), frameless, false);
}

/// [`post_create_window`] for a window being restored: on macOS, when the place it was saved at
/// is on no display now (one was unplugged since), it opens at the default place instead.
pub fn post_create_restored_window(
    state: &Arc<AppState>,
    url: &str,
    label: &str,
    (x, y, w, h): (i32, i32, i32, i32),
    frameless: bool,
) {
    post_create_window_with(state, url, label, (x, y, w, h), frameless, true);
}

pub fn post_create_window_with(
    state: &Arc<AppState>,
    url: &str,
    label: &str,
    (x, y, w, h): (i32, i32, i32, i32),
    frameless: bool,
    keep_on_a_display: bool,
) {
    let mut task = CreateWindowTask::new(
        state.clone(), url.to_string(), label.to_string(),
        x, y, w, h, frameless, keep_on_a_display,
    );
    tracing::info!(
        label = %label,
        on_ui_thread = currently_on(ThreadId::UI) != 0,
        "[create-window] post_create_window: calling post_task"
    );
    post_task(ThreadId::UI, Some(&mut task));
    tracing::info!(label = %label, "[create-window] post_create_window: post_task returned");
}

/// Where a new window opens. macOS: a window being restored whose saved place is on no display now
/// (one was unplugged since) opens at the default place, not off screen. NSScreen is asked here, on
/// the UI thread; a pool window is parked off screen on purpose, so only a restored one is checked.
pub(super) fn bounds_for_new_window(rect: (i32, i32, i32, i32), keep_on_a_display: bool) -> (i32, i32, i32, i32) {
    #[cfg(target_os = "macos")]
    if keep_on_a_display {
        return crate::commands::window::keep_on_a_display(rect, crate::app::display_work_area_at);
    }
    let _ = keep_on_a_display;
    rect
}
