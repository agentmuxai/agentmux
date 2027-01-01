// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// CEF UI thread task dispatch.
//
// All CEF Views operations (Window::close, minimize, maximize, etc.) must run
// on the CEF UI thread. IPC commands arrive on tokio threads. This module
// provides tasks that can be posted to the UI thread via post_task().
//
// Key insight: don't pass Browser/Window handles across threads. Instead,
// pass Arc<AppState> and look up the browser on the UI thread.
//
// Used on Linux (and macOS). On Windows, Win32 APIs are used directly since
// they are safe to call from any thread.
//
// This module was split from a single `ui_tasks` file into category submodules
// (pure reorganization — zero logic / public-API changes). Every task type and
// `post_*` / `get_*` function is re-exported below so external call sites keep
// using `crate::ui_tasks::…` unchanged.

use std::sync::Arc;
use cef::*;
use crate::state::AppState;

mod window;
#[cfg(not(target_os = "windows"))]
mod close_after_panes;
#[cfg(not(target_os = "windows"))]
mod hide_window;
mod page_fade;
#[cfg(target_os = "windows")]
mod main_focus;
pub(crate) mod focus;
#[cfg(any(target_os = "linux", test))]
mod linux_activate;
#[cfg(target_os = "linux")]
mod x11_window_id;
#[cfg(not(target_os = "windows"))]
mod window_maximized;
mod drag;
mod drain_floaters;
mod pool;
#[allow(dead_code)]
pub(crate) mod floater_focus;
mod popup;
mod pane_geometry;
#[cfg(target_os = "windows")]
mod snap_preview;
#[cfg(any(target_os = "macos", test))]
pub(crate) mod first_press;
#[cfg(target_os = "macos")]
pub mod pane_hole_mask;
#[cfg(target_os = "macos")]
mod pane_hole_mouse;
mod platform_macos;
#[cfg(target_os = "windows")]
pub(crate) mod stall_watch;

mod create_window;
pub use create_window::{post_create_restored_window, post_create_window, post_create_window_with};
pub use window::*;
#[cfg(not(target_os = "windows"))]
pub use hide_window::post_window_shown;
pub use page_fade::post_page_fade;
#[cfg(target_os = "linux")]
pub(crate) use x11_window_id::x11_window_id_blocking;
#[cfg(not(target_os = "windows"))]
pub use window_maximized::*;
pub use drag::*;
pub use pool::*;
pub use popup::{post_close_popup, post_close_popup_window, post_show_popup};
pub use pane_geometry::*;
// `clear_pane_swizzle_statics` is always present (real impl on macOS, no-op
// elsewhere) and is the only cross-platform item in `platform_macos`. The
// remaining swizzle statics/fns are macOS-only, so glob-importing the module
// only makes sense there.
// `clear_pane_swizzle_statics` (real impl on macOS, no-op elsewhere) is called
// from the Views browser-pane detach path, which Windows has in Views pane mode.
pub(crate) use platform_macos::clear_pane_swizzle_statics;
#[cfg(target_os = "macos")]
pub(crate) use platform_macos::*;

/// Get the CEF Views Window for a browser label on the UI thread.
pub(crate) fn get_window_on_ui(state: &Arc<AppState>, label: &str) -> Option<Window> {
    // Phase H.2.b — reducer-aware lookup with fallback.
    if let Some(mut browser) = state.get_browser(label) {
        if let Some(browser_view) = browser_view_get_for_browser(Some(&mut browser)) {
            if let Some(window) = browser_view.window() {
                return Some(window);
            }
        }
    }
    // On Linux/macOS a loaded BrowserView can lose its Window reference (`browser_view.window()` returns None).
    // The Window cached at on_window_created stays valid for the window's lifetime; use it when the live lookup
    // has no window, as the other window tasks already do.
    state.windows.lock().get(label).cloned()
}

/// Every close the host decided on comes through here, so the window is marked as decided: what
/// its close runs into on the way (`can_close`, a WM_CLOSE) is not asked about again
/// (`commands::window::close_ask`).
pub fn post_close_window(state: &Arc<AppState>, label: &str) {
    crate::commands::window::close_ask::approve(label);
    // Linux and macOS: a window with a Browser pane still closing waits for it (close_after_panes).
    #[cfg(not(target_os = "windows"))]
    close_after_panes::close_when_panes_are_gone(state, label);
    #[cfg(target_os = "windows")]
    {
        state.browser_panes.close_with_window(state, label);
        let mut task = CloseWindowTask::new(state.clone(), label.to_string());
        post_task(ThreadId::UI, Some(&mut task));
    }
}
