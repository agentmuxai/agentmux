// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The Windows adapter for the input owner: turns window messages, IPC and
//! pane layout into machine events, and runs the machine's effects on the UI
//! thread. Every focus change goes through here; nothing else sets a pane's or
//! the app's keyboard focus on Windows.
//! docs/specs/SPEC_BROWSER_PANE_INPUT_OWNER_2026_10_15.md §3.2.

use std::collections::HashSet;
use std::sync::{Arc, LazyLock, OnceLock};

use cef::*;
use parking_lot::Mutex;

use crate::state::{AppState, BrowserPaneLifecycle};

use super::machine::{Effect, Event, Owner, Surface};
use super::registry;

/// The app state, for the top-level window hook, which Windows calls without one.
static STATE: OnceLock<Arc<AppState>> = OnceLock::new();

/// Give the top-level window hook the app state, and install the input
/// diagnostics (`watch`). Idempotent; called on the UI thread.
pub fn set_state(state: &Arc<AppState>) {
    let _ = STATE.set(state.clone());
    super::watch::install(state);
    crate::ui_tasks::stall_watch::install();
}

/// The app state the top-level window hook was given, if it has been.
pub fn app_state() -> Option<Arc<AppState>> {
    STATE.get().cloned()
}

/// Step `window`'s machine and run what it returns. Tells the window's frontend
/// when whether it is active, or where the keyboard is, changed
/// (`input-owner-changed`).
pub fn dispatch(state: &Arc<AppState>, window: &str, event: Event) {
    for effect in registry::step(window, event) {
        run(state, window, effect);
    }
    if let Some(report) = registry::report_if_changed(window) {
        crate::events::emit_event_to_window(state, window, "input-owner-changed", &report.to_json());
    }
}

// ── Events ───────────────────────────────────────────────────────────────

/// The frontend selected pane `block` (`browser_pane_focus`).
pub fn select_pane(state: &Arc<AppState>, block: &str) {
    match state.browser_pane_window_label(block) {
        Some(window) => select(state, &window, Owner::Pane(block.to_string())),
        None => tracing::warn!("[input] select of pane {block} with no window"),
    }
}

/// The frontend selected the app's own content in `window` (`main_window_focus`).
pub fn select_app(state: &Arc<AppState>, window: &str) {
    select(state, window, Owner::App);
}

/// A selection in `window`. A window in the foreground whose activation was
/// never seen (it came before the window's hook) is made active first, so the
/// selection is applied rather than kept for an activation that won't come.
fn select(state: &Arc<AppState>, window: &str, owner: Owner) {
    if let Some(hwnd) = state.window_hwnd(window) {
        activate_if_foreground(state, window, hwnd);
    }
    dispatch(state, window, Event::Select(owner));
}

/// The top-level window `hwnd` was just hooked. If it is already the foreground
/// window, no activation message will say so: its machine starts active.
/// Posted, so the window's label is bound by the time it runs.
pub fn window_hooked(hwnd: *mut std::ffi::c_void) {
    let Some(state) = STATE.get() else { return };
    let mut task = WindowHookedTask::new(state.clone(), hwnd as isize);
    post_task(ThreadId::UI, Some(&mut task));
}

wrap_task! {
    struct WindowHookedTask {
        state: Arc<AppState>,
        hwnd: isize,
    }
    impl Task {
        fn execute(&self) {
            let window = self.state.label_for_hwnd(self.hwnd as _);
            if let Some(window) = window.filter(|w| !crate::pane_backend::window_is_views(&self.state, w)) {
                activate_if_foreground(&self.state, &window, self.hwnd);
            }
        }
    }
}

/// Top-level windows being looked at until they are in front (`wait_for_front`), so each has one task going.
static AWAITING_FRONT: LazyLock<Mutex<HashSet<isize>>> = LazyLock::new(Default::default);

/// How long between looks at a window that is not in front yet.
const FRONT_LOOK_MS: i64 = 100;

/// `hwnd` is in front, or may get there, with nothing to say so: a window activated in the background gets no second
/// `WM_ACTIVATE` or `WM_ACTIVATEAPP` when it comes forward, and one activated while still hidden is ignored then. So
/// the window is looked at now and every `FRONT_LOOK_MS` after, until it is in front, when its machine is told, or
/// there is nothing left to look for (`look_for_front`). Posted: the callers are inside a message or event handler.
pub fn wait_for_front(hwnd: *mut std::ffi::c_void) {
    let Some(state) = STATE.get() else { return };
    if AWAITING_FRONT.lock().insert(hwnd as isize) {
        let mut task = FrontTask::new(state.clone(), hwnd as isize);
        post_task(ThreadId::UI, Some(&mut task));
    }
}

wrap_task! {
    struct FrontTask {
        state: Arc<AppState>,
        hwnd: isize,
    }
    impl Task {
        fn execute(&self) {
            if look_for_front(&self.state, self.hwnd) {
                let mut again = FrontTask::new(self.state.clone(), self.hwnd);
                post_delayed_task(ThreadId::UI, Some(&mut again), FRONT_LOOK_MS);
            } else {
                AWAITING_FRONT.lock().remove(&self.hwnd);
            }
        }
    }
}

/// One look: tells the machine of `hwnd` if it is in front. Returns whether to look again: not once the window is
/// gone or counted active, and not once another window of the app is in front. `hwnd` is then no longer the thread's
/// active window, so it gets an activation message when it comes forward.
fn look_for_front(state: &Arc<AppState>, hwnd: isize) -> bool {
    let raw = hwnd as *mut std::ffi::c_void;
    if unsafe { windows_sys::Win32::UI::WindowsAndMessaging::IsWindow(raw as _) } == 0 {
        return false;
    }
    let Some(window) = state.label_for_hwnd(raw as _) else { return false };
    if crate::pane_backend::window_is_views(state, &window) || registry::is_active(&window) {
        return false;
    }
    if is_foreground(hwnd) && unsafe { crate::client::wndproc::seen_by_the_user(raw) } {
        dispatch(state, &window, Event::InFront);
        return false;
    }
    !another_of_ours_is_in_front(hwnd)
}

/// Whether the foreground window belongs to this process and is not `hwnd`.
fn another_of_ours_is_in_front(hwnd: isize) -> bool {
    use windows_sys::Win32::UI::WindowsAndMessaging::{GetAncestor, GetForegroundWindow, GA_ROOT};
    let fg = unsafe { GetForegroundWindow() };
    !fg.is_null()
        && unsafe { GetAncestor(fg, GA_ROOT) } as isize != hwnd
        && unsafe { crate::client::wndproc::is_own_window(fg) }
}

/// A click in pane `block`'s page (`WM_LBUTTONDOWN` in its windows).
pub fn pane_pointer_down(state: &Arc<AppState>, block: &str) {
    crate::browser_api::last_input::note(block);
    if let Some(window) = state.browser_pane_window_label(block) {
        dispatch(state, &window, Event::PanePointerDown(block.to_string()));
    }
}

/// `WM_SETFOCUS` reached one of pane `block`'s windows (after Chromium handled it).
pub fn pane_focus_gained(state: &Arc<AppState>, block: &str) {
    if let Some(window) = state.browser_pane_window_label(block) {
        dispatch(state, &window, Event::FocusGained(Surface::Pane(block.to_string())));
    }
}

/// Pane `block`'s browser was created.
pub fn pane_live(state: &Arc<AppState>, block: &str) {
    if let Some(window) = state.browser_pane_window_label(block) {
        dispatch(state, &window, Event::PaneLive(block.to_string()));
    }
}

/// Pane `block` was laid out in `window`: at 0×0 (its tab isn't the visible one)
/// or with a size.
pub fn pane_laid_out(state: &Arc<AppState>, window: &str, block: &str, collapsed: bool) {
    let event = if collapsed { Event::PaneCollapsed(block.to_string()) } else { Event::PaneShown(block.to_string()) };
    dispatch(state, window, event);
}

/// Pane `block` is about to be destroyed: if it has the keyboard, the app takes
/// it before its window goes.
pub fn pane_closing(state: &Arc<AppState>, block: &str) {
    if let Some(window) = registry::window_of_pane(block) {
        dispatch(state, &window, Event::PaneClosing(block.to_string()));
    }
}

/// Pane `block` was destroyed.
pub fn pane_gone(state: &Arc<AppState>, block: &str) {
    if let Some(window) = registry::window_of_pane(block) {
        dispatch(state, &window, Event::PaneGone(block.to_string()));
    }
    // A pane redocked out of a floating window dies with that window, whose
    // machine can't hand the keyboard on. If nothing holds it once the pane is
    // gone, the app of the window the user is in takes it.
    let mut task = OrphanedFocusTask::new(state.clone());
    post_delayed_task(ThreadId::UI, Some(&mut task), ORPHAN_CHECK_AFTER_MS);
}

/// How long after a pane is destroyed to check that some window still has the keyboard.
const ORPHAN_CHECK_AFTER_MS: i64 = 50;

/// The top-level window `hwnd` was activated or deactivated (`WM_ACTIVATE`), or
/// its app was (`WM_ACTIVATEAPP`). Called before CEF's own handling; the effects
/// are posted, so they run after it. `visible`: an invisible pool window's
/// activation is handed back elsewhere.
///
/// Only the foreground window counts as active. Windows also activates a window
/// in the background, without the keyboard, when something in it takes focus
/// while another app is in front (a new pane's page does); the user then isn't
/// in it, and the app's focus reclaim refuses to run there. Such a window
/// becomes active when it comes to the foreground.
pub fn window_activation(hwnd: *mut std::ffi::c_void, active: bool, visible: bool) {
    activation(hwnd, active, visible, true);
}

/// The app came to the foreground or left it (`WM_ACTIVATEAPP`, sent to each of
/// its top-level windows): as `window_activation`, for whichever of them is the
/// foreground window, without logging the others.
pub fn app_activation(hwnd: *mut std::ffi::c_void, active: bool, visible: bool) {
    activation(hwnd, active, visible, false);
}

fn activation(hwnd: *mut std::ffi::c_void, active: bool, visible: bool, report_background: bool) {
    let Some(state) = STATE.get() else { return };
    let Some(window) = state.label_for_hwnd(hwnd as _) else { return };
    // A window with Views panes: its delegate tells the Views adapter (`pane_backend`); both
    // would drive the same per-window machine.
    if crate::pane_backend::window_is_views(state, &window) {
        return;
    }
    if !active {
        dispatch(state, &window, Event::Deactivated);
        return;
    }
    if !visible {
        return;
    }
    if !activate_if_foreground(state, &window, hwnd as isize) {
        // The foreground may still be on its way; look once more.
        let mut task = ForegroundCheckTask::new(state.clone(), window, hwnd as isize, report_background);
        post_delayed_task(ThreadId::UI, Some(&mut task), FOREGROUND_CHECK_AFTER_MS);
    }
}

/// How long after an activation that wasn't (yet) the foreground to look again.
const FOREGROUND_CHECK_AFTER_MS: i64 = 50;

/// Whether `hwnd` is the root of the foreground window.
fn is_foreground(hwnd: isize) -> bool {
    use windows_sys::Win32::UI::WindowsAndMessaging::{GetAncestor, GetForegroundWindow, GA_ROOT};
    let fg = unsafe { GetForegroundWindow() };
    !fg.is_null() && unsafe { GetAncestor(fg, GA_ROOT) } as isize == hwnd
}

/// Tell `window`'s machine it is active if `hwnd` is the foreground window and
/// the machine doesn't know yet. Returns whether `hwnd` is the foreground window.
fn activate_if_foreground(state: &Arc<AppState>, window: &str, hwnd: isize) -> bool {
    if !is_foreground(hwnd) {
        return false;
    }
    if !registry::is_active(window) {
        dispatch(state, window, Event::Activated);
    }
    true
}

wrap_task! {
    struct ForegroundCheckTask {
        state: Arc<AppState>,
        window: String,
        hwnd: isize,
        report_background: bool,
    }
    impl Task {
        fn execute(&self) {
            if activate_if_foreground(&self.state, &self.window, self.hwnd) {
                return;
            }
            if self.report_background {
                tracing::info!(
                    "[input] win={} activated in the background; waiting for it to come to the foreground",
                    self.window,
                );
            }
            wait_for_front(self.hwnd as *mut std::ffi::c_void);
        }
    }
}

/// The top-level window `hwnd` was shown, or restored from minimized.
pub fn window_shown(hwnd: *mut std::ffi::c_void) {
    let Some(state) = STATE.get() else { return };
    let window = state.label_for_hwnd(hwnd as _);
    if let Some(window) = window.filter(|w| !crate::pane_backend::window_is_views(state, w)) {
        dispatch(state, &window, Event::WindowShown);
    }
    wait_for_front(hwnd);
}

// ── Effects ──────────────────────────────────────────────────────────────

fn run(state: &Arc<AppState>, window: &str, effect: Effect) {
    match effect {
        Effect::FocusApp => {
            let mut task = FocusTask::new(state.clone(), window.to_string(), Owner::App);
            post_task(ThreadId::UI, Some(&mut task));
        }
        Effect::FocusPane(block) => {
            let mut task = FocusTask::new(state.clone(), window.to_string(), Owner::Pane(block));
            post_task(ThreadId::UI, Some(&mut task));
        }
        Effect::RaisePanes => {
            let mut task = RaisePanesTask::new(state.clone(), window.to_string());
            post_task(ThreadId::UI, Some(&mut task));
        }
        Effect::Verify { seq, after_ms } => {
            let mut task = VerifyTask::new(state.clone(), window.to_string(), seq);
            post_delayed_task(ThreadId::UI, Some(&mut task), after_ms as i64);
        }
        Effect::Warn(reason) => tracing::warn!("[input] win={window} {reason}"),
    }
}

wrap_task! {
    struct FocusTask {
        state: Arc<AppState>,
        window: String,
        owner: Owner,
    }
    impl Task {
        fn execute(&self) {
            // Posted after the step that asked for it: run it only if it is
            // still what the machine asks for, in a window still active.
            if !registry::still_requested(&self.window, &self.owner) {
                tracing::info!("[input] win={} focus on {} dropped: superseded or the window is inactive", self.window, self.owner);
                return;
            }
            match &self.owner {
                Owner::App => {
                    let task = crate::ui_tasks::MainFocusReclaimTask::new(self.state.clone(), self.window.clone());
                    task.execute();
                }
                Owner::Pane(block) => self.state.browser_panes.give_keyboard(block, &self.state),
            }
        }
    }
}

wrap_task! {
    struct RaisePanesTask {
        state: Arc<AppState>,
        window: String,
    }
    impl Task {
        fn execute(&self) {
            raise_panes(&self.state, &self.window);
        }
    }
}

wrap_task! {
    struct VerifyTask {
        state: Arc<AppState>,
        window: String,
        seq: u64,
    }
    impl Task {
        fn execute(&self) {
            let surface = focus_surface(&self.state, &self.window);
            dispatch(&self.state, &self.window, Event::Verify { seq: self.seq, surface });
        }
    }
}

wrap_task! {
    struct OrphanedFocusTask {
        state: Arc<AppState>,
    }
    impl Task {
        fn execute(&self) {
            use windows_sys::Win32::UI::Input::KeyboardAndMouse::GetFocus;
            use windows_sys::Win32::UI::WindowsAndMessaging::{GetAncestor, GetForegroundWindow, GA_ROOT};
            if !unsafe { GetFocus() }.is_null() {
                return;
            }
            let fg = unsafe { GetForegroundWindow() };
            if fg.is_null() {
                return;
            }
            let root = unsafe { GetAncestor(fg, GA_ROOT) };
            if let Some(window) = self.state.label_for_hwnd(root) {
                tracing::info!("[input] win={window} the keyboard was nowhere after a pane closed");
                select(&self.state, &window, Owner::App);
            }
        }
    }
}

/// Where Win32 keyboard focus is, as seen from `window`.
fn focus_surface(state: &Arc<AppState>, window: &str) -> Surface {
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::GetFocus;
    use windows_sys::Win32::UI::WindowsAndMessaging::{GetAncestor, GA_ROOT};
    let focus = unsafe { GetFocus() };
    if focus.is_null() {
        return Surface::Elsewhere;
    }
    let root = unsafe { GetAncestor(focus, GA_ROOT) } as isize;
    if let Some(own) = state.window_hwnd(window) {
        if own != root {
            return Surface::Elsewhere;
        }
    }
    match crate::browser_pane::hwnd::pane_block_for_hwnd(focus) {
        Some(block) => Surface::Pane(block),
        None => Surface::App,
    }
}

/// Put every live, laid-out pane of `window` above the app's own child windows,
/// so a visible pane takes its wheel and clicks. Logs a pane that something
/// covered: the window the pointer would have reached at the pane's centre.
fn raise_panes(state: &Arc<AppState>, window: &str) {
    use windows_sys::Win32::Foundation::{POINT, RECT};
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        GetAncestor, GetClassNameW, GetWindowRect, IsChild, SetWindowPos, WindowFromPoint, GA_ROOT,
        SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE,
    };
    let panes: Vec<(String, String)> = state
        .host_state
        .lock()
        .browser_panes
        .values()
        .filter(|e| e.window_label == window && e.lifecycle == BrowserPaneLifecycle::Live)
        .map(|e| (e.block_id.clone(), e.label.clone()))
        .collect();
    for (block, label) in panes {
        let Some(wrapper) = crate::browser_pane::wrapper::peek_wrapper_hwnd(&label) else { continue };
        let wrapper = wrapper as *mut std::ffi::c_void;
        let mut rect = RECT { left: 0, top: 0, right: 0, bottom: 0 };
        if unsafe { GetWindowRect(wrapper, &mut rect) } == 0 || rect.right <= rect.left || rect.bottom <= rect.top {
            continue;
        }
        let centre = POINT { x: (rect.left + rect.right) / 2, y: (rect.top + rect.bottom) / 2 };
        // The window of this pane's own top-level window that the pointer
        // reaches at the pane's centre, if not the pane's own. Another app's
        // window in front of the whole window isn't something covering the pane.
        let root = unsafe { GetAncestor(wrapper, GA_ROOT) };
        let cover = || {
            let hit = unsafe { WindowFromPoint(centre) };
            if hit.is_null() || hit == wrapper || unsafe { IsChild(wrapper, hit) } != 0 {
                return None;
            }
            if unsafe { GetAncestor(hit, GA_ROOT) } != root {
                return None;
            }
            let mut class = [0u16; 64];
            let n = unsafe { GetClassNameW(hit, class.as_mut_ptr(), class.len() as i32) };
            Some(format!("{:p} class={}", hit, String::from_utf16_lossy(&class[..n.max(0) as usize])))
        };
        let before = cover();
        unsafe {
            SetWindowPos(wrapper, std::ptr::null_mut(), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
        }
        if let Some(by) = before {
            let after = cover().map_or("uncovered now".to_string(), |by| format!("still covered by {by}"));
            tracing::info!(
                "[input] win={window} pane:{} was covered at its centre by {by}; raised, {after}",
                block.get(..8).unwrap_or(&block),
            );
        }
    }
}
