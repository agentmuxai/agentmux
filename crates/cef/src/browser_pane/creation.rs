// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! UI-thread task that actually creates a CEF browser pane.
//!
//! Moved out of the former `browser_panes` module during Phase 3 of the pane modularization
//! split (see `docs/specs/SPEC_BROWSER_PANE_MODULARIZATION.md` §6). The task
//! structure here is a straight lift — same pre-flight checks, same
//! `browser_host_create_browser` call. `BrowserPaneManager::create` still
//! calls `post_task(ThreadId::UI, ..)` with an instance of this task; the
//! only change is the import path.
//!
//! Dependencies (one-way, no cycle):
//!   - `cef::*` for CEF types and the `wrap_task!` macro.
//!   - `crate::state::AppState` for the label queue and the Arc passed to
//!     the pane's handler.
//!   - `crate::client::{AgentMuxHandler, AgentMuxClient}` for the pane's
//!     CEF client, a one-way dependency (Phase 4 moved the pane callbacks
//!     themselves into `browser_pane/callbacks.rs`).
//!   - `crate::commands::window::resolve_own_window_hwnd` to resolve the parent
//!     HWND from the pane's target `window_label` (CEF Views returns null on
//!     Alloy, so the Windows native-child path needs the HWND explicitly).

use crate::browser_pane::identity::address_for_log;
use std::sync::Arc;

use cef::*;

use crate::state::AppState;

wrap_task! {
    pub struct CreateBrowserPaneTask {
        state: Arc<AppState>,
        block_id: String,
        label: String,
        url: String,
        rect: Rect,
        // The pane's TARGET top-level window. Both platforms read it:
        // Linux/macOS looks up the CefWindow to attach the overlay to (in
        // `state.windows`); Windows resolves it to the parent HWND via
        // `resolve_own_window_hwnd`, so a redocked pane is parented to its target
        // window rather than the process's first-visible top-level (the floater).
        window_label: String,
    }

    impl Task {
        fn execute(&self) {
            // Running on the CEF UI thread.
            use crate::browser_pane::open_timing::{self, Phase};
            open_timing::mark(&self.block_id, Phase::Started);
            //
            // Two completely separate paths by platform:
            //   - Windows: native child window via WindowInfo::set_as_child +
            //     browser_host_create_browser. Requires the parent HWND,
            //     resolved from `window_label` via `resolve_own_window_hwnd`.
            //   - Linux / macOS: CEF Views via browser_view_create +
            //     Window::add_overlay_view. The Windows native-child path does
            //     not work on Wayland (cef#2804) and is officially unsupported
            //     on macOS. We use AddOverlayView (not AddChildView) so the
            //     pane cohabits cleanly with the host UI's full-window
            //     BrowserView. See
            //     `docs/specs/embedded-browser-panes-linux-macos-2026-05-03.md`.

            // The jar this tab browses in (its `browser:identity`), shared by
            // both paths (`identity::pane_jar_step`). One that can't be made
            // fails the pane rather than falling back to the shared jar, which
            // would put the tab in your Personal session.
            use crate::browser_pane::identity::{self, PaneJarStep};
            use crate::browser_panes::unmade;
            let cache_root = self.state.cef_cache_dir.lock().clone();
            // The tab may have closed or been re-created since this task was
            // posted (a busy app, a wait for its profile), and a browser made
            // now would be one nothing tracks.
            let still_wanted = || self.state.live_browser_pane_label(&self.block_id).as_deref() == Some(self.label.as_str());

            if crate::pane_backend::label_is_views(&self.label) {
                let jar = match identity::pane_jar_step(&self.block_id, &self.label, cache_root.as_deref(), still_wanted) {
                    PaneJarStep::Create(jar) => jar,
                    PaneJarStep::Retry => return retry_later(self),
                    PaneJarStep::Abort => {
                        unmade::take(&self.label);
                        return;
                    }
                };
                let rect = unmade::take(&self.label).unwrap_or_else(|| self.rect.clone());
                crate::browser_pane::creation_views::create_browser_pane_view(
                    self.state.clone(),
                    self.block_id.clone(),
                    self.label.clone(),
                    self.url.clone(),
                    rect,
                    self.window_label.clone(),
                    jar,
                );
                open_timing::mark(&self.block_id, Phase::Handed);
                return;
            }

            #[cfg(target_os = "windows")]
            {
                // Resolve the parent HWND from the pane's TARGET `window_label`,
                // NOT `find_own_top_level_window` (which returns the process's
                // FIRST visible top-level). Under redock churn the still-alive
                // floater is that first window, so the redocked pane was parented
                // to the dying floater and cascade-destroyed when its HWND died
                // → black render. Proven via the `create-parent` pane-trace:
                // requested_window=main but parent_hwnd == the floater's HWND.
                // Every window is in the table before its page starts, so a label
                // without a window means the window is gone: no pane is made, in
                // no other window either. The entry stays, and a create for the
                // same block from another window closes it and is replayed there.
                let parent = unsafe { crate::commands::window::resolve_own_window_hwnd(&self.state, &self.window_label) };
                let Some(parent_hwnd_raw) = parent else {
                    tracing::warn!(block_id = %self.block_id, window_label = %self.window_label, "the target window is gone — no browser pane made");
                    return;
                };

                // The parent the pane actually got, for `pane-trace` (see `trace_create_parent`).
                trace_create_parent(&self.state, &self.block_id, &self.window_label, parent_hwnd_raw as _);

                // Phase B.5 (window_meta step d) — pre-create handoff.
                // Browser panes are not top-level windows; the kind value here
                // is irrelevant (on_after_created skips the taskbar/report-open
                // logic for browser-pane-* labels).
                // Phase F.1 — routed through the host reducer.
                self.state.host_dispatch(
                    crate::reducer::HostCommand::EnqueuePendingWindowCreation {
                        entry: crate::state::PendingWindowCreation {
                            label: self.label.clone(),
                            kind: crate::state::WindowKind::FullInstance,
                            parent_instance_id: None,
                        },
                    },
                );

                // By label: the queue head may be another creation's entry.
                let dequeue = || {
                    self.state.host_dispatch(
                        crate::reducer::HostCommand::TakePendingWindowCreation {
                            label: self.label.clone(),
                        },
                    );
                };

                let mut request_context =
                    match identity::pane_jar_step(&self.block_id, &self.label, cache_root.as_deref(), still_wanted) {
                        PaneJarStep::Create(jar) => jar,
                        PaneJarStep::Retry => {
                            dequeue();
                            return retry_later(self);
                        }
                        PaneJarStep::Abort => {
                            dequeue();
                            unmade::take(&self.label);
                            return;
                        }
                    };
                let rect = unmade::take(&self.label).unwrap_or_else(|| self.rect.clone());

                // App-owned wrapper HWND, WS_CHILD of the target window at the
                // pane's rect — CEF's browser embeds INTO this instead of
                // directly into the target window. See browser_pane::wrapper's
                // module doc for why: reparenting our own wrapper out to
                // top-level and then destroying it (not CEF's own HWND, not
                // close_browser()) is what gets a reliable renderer teardown
                // without risking the close_browser cascade into main.
                // SPEC_BROWSER_PANE_WINDOWS_TEARDOWN_SPIKE_2026_07_03.md +
                // retro-browser-pane-renderer-leak-2026-07-07.md.
                let wrapper_hwnd = match crate::browser_pane::wrapper::create_wrapper(
                    &self.label,
                    parent_hwnd_raw,
                    &rect,
                ) {
                    Ok(h) => h,
                    Err(e) => {
                        tracing::error!(block_id = %self.block_id, label = %self.label, error = %e, "[pane-wrapper] create failed — aborting browser pane creation");
                        dequeue();
                        return;
                    }
                };

                let handler = crate::client::AgentMuxHandler::new_for_creation(self.state.clone(), true, &self.label);
                let mut client = Some(crate::client::AgentMuxClient::for_handler(handler, true, false));

                let url_cef = CefString::from(self.url.as_str());
                let settings = BrowserSettings::default();

                let parent_hwnd = sys::HWND(wrapper_hwnd as *mut _);
                // CEF's browser fills the wrapper's entire client area — the
                // wrapper itself already sits at `rect` within the target
                // window, so CEF's local rect is (0,0)-origin at the same size.
                let local_rect = Rect {
                    x: 0,
                    y: 0,
                    width: rect.width,
                    height: rect.height,
                };
                // Use the clean set_as_child helper — it fills style/parent/bounds
                // correctly and leaves other fields zeroed (in particular `window`
                // which is an OUTPUT field filled by CEF).
                let mut window_info = WindowInfo::default().set_as_child(parent_hwnd, &local_rect);
                // Match the main process runtime style (ALLOY throughout the app).
                window_info.runtime_style = RuntimeStyle::ALLOY;

                let result = browser_host_create_browser(
                    Some(&window_info),
                    client.as_mut(),
                    Some(&url_cef),
                    Some(&settings),
                    crate::client::shift_menu::pane_extra_info().as_mut(), // extra_info: marks this browser a pane's (shift_menu.rs)
                    request_context.as_mut(),
                );

                if result == 0 {
                    tracing::error!(block_id = %self.block_id, "browser_host_create_browser returned 0");
                    // Cleanup-on-failure — mirrors floating_pane.rs: the wrapper
                    // was already created + shown; without destroying it here it
                    // sits on screen as a phantom empty child window.
                    crate::browser_pane::wrapper::take_wrapper_hwnd(&self.label);
                    crate::browser_pane::wrapper::destroy_wrapper_hwnd(wrapper_hwnd);
                    dequeue();
                    return;
                }

                open_timing::mark(&self.block_id, Phase::Handed);
                tracing::info!(
                    block_id = %self.block_id,
                    label = %self.label,
                    url = %address_for_log(&self.block_id, &self.url),
                    x = rect.x, y = rect.y,
                    w = rect.width, h = rect.height,
                    "browser pane created on UI thread"
                );
            }
        }
    }
}

/// Try `task` again in 100 ms: its pane's profile is still opening.
fn retry_later(task: &CreateBrowserPaneTask) {
    let mut again = CreateBrowserPaneTask::new(
        task.state.clone(),
        task.block_id.clone(),
        task.label.clone(),
        task.url.clone(),
        task.rect.clone(),
        task.window_label.clone(),
    );
    post_delayed_task(ThreadId::UI, Some(&mut again), 100);
}

/// [pane-trace] CONFIRM the parent window. `find_own_top_level_window`
/// returns the process's FIRST visible top-level, NOT necessarily
/// `window_label`'s window. Under redock churn the dying floater can
/// be that first window, so the freshly-redocked pane gets parented
/// to it and is cascade-destroyed when the floater's HWND dies
/// (child-before-parent) → black render. If `actual_parent_label`
/// here is a `floating-*` while `requested_window` is `main`, that's
/// the bug. DO NOT REMOVE (see browser_pane::trace).
#[cfg(target_os = "windows")]
fn trace_create_parent(state: &AppState, block_id: &str, window_label: &str, parent_hwnd: isize) {
    let actual_parent_label = state.label_for_hwnd(parent_hwnd as _);
    crate::browser_pane::trace::pane_trace(
        block_id,
        "create-parent",
        &format!("requested_window={window_label} parent_hwnd={parent_hwnd:?} actual_parent_label={actual_parent_label:?}"),
    );
}
