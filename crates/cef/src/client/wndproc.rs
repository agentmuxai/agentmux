// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Win32 frameless window setup + wndproc subclass. Extracted from
//! client/mod.rs in task #182 PR-G.

/// Map of top-level HWND -> original WndProc for the focus-restore subclass
/// installed by `install_top_level_focus_restore_hook`.
#[cfg(target_os = "windows")]
static FOCUS_RESTORE_WNDPROCS: std::sync::LazyLock<
    std::sync::Mutex<std::collections::HashMap<usize, isize>>,
> = std::sync::LazyLock::new(|| std::sync::Mutex::new(std::collections::HashMap::new()));

/// What to do when a top-level window of ours is activated, given whether the
/// user can see it (`activated_visible`), whether the window it took
/// activation from is one the user can see (`previous_visible`), and whether
/// an earlier invisible activation already remembered a window to hand back
/// to (`remembered`).
///
/// An invisible window (a hidden or off-screen pre-warmed pool window) must
/// never keep activation: it takes keyboard focus with it, so the user's
/// typing goes to a window they cannot see. Pool refills activate the new
/// window during its creation (`window_create_top_level`), and Windows then
/// makes it the foreground window.
/// docs/reports/REPORT_INPUT_FOCUS_STOLEN_BY_POOL_REFILL_2026_10_03.md
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum InvisibleActivation {
    /// A window the user can see was activated: forget any remembered target.
    Forget,
    /// Remember the previous window and hand activation back to it.
    HandBackToPrevious,
    /// Hand activation back to the window remembered earlier (a chain of pool
    /// windows activating one after another).
    HandBackToRemembered,
    /// Nothing to hand back to.
    Nothing,
}

pub(crate) fn invisible_activation(
    activated_visible: bool,
    previous_visible: bool,
    remembered: bool,
) -> InvisibleActivation {
    if activated_visible {
        InvisibleActivation::Forget
    } else if previous_visible {
        InvisibleActivation::HandBackToPrevious
    } else if remembered {
        InvisibleActivation::HandBackToRemembered
    } else {
        InvisibleActivation::Nothing
    }
}

/// Whether an activated window counts as one the person can see. A floating pane an agent opened does not until the
/// person clicks it: the activation it gets while its browser is created was asked for by nobody.
pub(crate) fn counts_as_seen(visible: bool, unasked: bool, by_click: bool) -> bool {
    visible && (by_click || !unasked)
}

/// Cold floating panes an agent opened, with when: see `counts_as_seen`.
#[cfg(target_os = "windows")]
static UNASKED: std::sync::LazyLock<std::sync::Mutex<std::collections::HashMap<usize, std::time::Instant>>> =
    std::sync::LazyLock::new(Default::default);

/// How long after it is created such a floater's own activation is handed back: its page asks for focus again about a
/// second after it first loads.
#[cfg(target_os = "windows")]
const UNASKED_FOR: std::time::Duration = std::time::Duration::from_secs(5);

/// `hwnd` is a floating pane being created that must not take the foreground.
#[cfg(target_os = "windows")]
pub(crate) fn note_unasked(hwnd: *mut std::ffi::c_void) {
    if let Ok(mut map) = UNASKED.lock() {
        map.retain(|_, since| since.elapsed() < UNASKED_FOR);
        map.insert(hwnd as usize, std::time::Instant::now());
    }
}

#[cfg(target_os = "windows")]
fn is_unasked(hwnd: *mut std::ffi::c_void) -> bool {
    UNASKED.lock().is_ok_and(|map| map.get(&(hwnd as usize)).is_some_and(|since| since.elapsed() < UNASKED_FOR))
}

/// The person clicked it: it is theirs from now on.
#[cfg(target_os = "windows")]
fn asked_for(hwnd: *mut std::ffi::c_void) {
    if let Ok(mut map) = UNASKED.lock() {
        map.remove(&(hwnd as usize));
    }
}

/// The window an invisible activation took focus from, waiting for
/// `WM_AGENTMUX_HAND_BACK_ACTIVATION` to give it back. 0 = none.
#[cfg(target_os = "windows")]
static HAND_BACK_TARGET: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

/// The invisible window that posted the pending hand-back. If it is destroyed
/// before the posted message runs (a pane-pool window whose browser creation
/// failed), the pending target is dropped with it. 0 = none.
#[cfg(target_os = "windows")]
static HAND_BACK_SOURCE: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

/// Posted to an invisible window that was just activated, so activation is
/// handed back after the activation (and the window creation that caused it)
/// has finished, not from inside `WM_ACTIVATE`.
#[cfg(target_os = "windows")]
const WM_AGENTMUX_HAND_BACK_ACTIVATION: u32 = windows_sys::Win32::UI::WindowsAndMessaging::WM_APP + 0x51;

/// Pool windows being promoted right now. A promote activates the window
/// while it is still hidden (window pool: `SetWindowPos` before the first
/// show; pane pool: while it waits for the renderer's snapshot), and it runs
/// on the IPC thread, so a hand-back posted to the UI thread could otherwise
/// run in that gap and take activation from the window the user is tearing
/// off. A window in this set counts as one the user can see.
#[cfg(target_os = "windows")]
static PROMOTING: std::sync::LazyLock<std::sync::Mutex<std::collections::HashSet<usize>>> =
    std::sync::LazyLock::new(|| std::sync::Mutex::new(std::collections::HashSet::new()));

/// Held by a pool promote for as long as its window may be active but not yet
/// visible. See `PROMOTING`.
#[cfg(target_os = "windows")]
pub(crate) struct PromoteActivationGuard(usize);

#[cfg(target_os = "windows")]
impl PromoteActivationGuard {
    pub(crate) fn new(hwnd: *mut std::ffi::c_void) -> Self {
        if let Ok(mut set) = PROMOTING.lock() {
            set.insert(hwnd as usize);
        }
        Self(hwnd as usize)
    }
}

#[cfg(target_os = "windows")]
impl Drop for PromoteActivationGuard {
    fn drop(&mut self) {
        if let Ok(mut set) = PROMOTING.lock() {
            set.remove(&self.0);
        }
    }
}

#[cfg(target_os = "windows")]
fn is_promoting(hwnd: *mut std::ffi::c_void) -> bool {
    PROMOTING.lock().map(|set| set.contains(&(hwnd as usize))).unwrap_or(false)
}

/// True if the user can see `hwnd`: shown, and on some monitor (pool windows
/// are parked at -32000,-32000, on none). A minimized window counts as seen,
/// since `MonitorFromWindow` uses its restored rect.
#[cfg(target_os = "windows")]
unsafe fn user_can_see(hwnd: *mut std::ffi::c_void) -> bool {
    use windows_sys::Win32::Graphics::Gdi::{MonitorFromWindow, MONITOR_DEFAULTTONULL};
    use windows_sys::Win32::UI::WindowsAndMessaging::{IsWindow, IsWindowVisible};
    !hwnd.is_null()
        && IsWindow(hwnd) != 0
        && IsWindowVisible(hwnd) != 0
        && !MonitorFromWindow(hwnd, MONITOR_DEFAULTTONULL).is_null()
}

#[cfg(target_os = "windows")]
unsafe fn is_own_window(hwnd: *mut std::ffi::c_void) -> bool {
    use windows_sys::Win32::System::Threading::GetCurrentProcessId;
    use windows_sys::Win32::UI::WindowsAndMessaging::GetWindowThreadProcessId;
    let mut pid = 0u32;
    GetWindowThreadProcessId(hwnd, &mut pid);
    pid == GetCurrentProcessId()
}

/// Handle `WM_AGENTMUX_HAND_BACK_ACTIVATION`: if the foreground window is
/// still an invisible window of ours, give activation back to the remembered
/// window. Re-checked here rather than decided in `WM_ACTIVATE`: a pool window
/// being promoted is activated while still hidden, then shown, and by the time
/// this runs it is the visible foreground window the user asked for.
#[cfg(target_os = "windows")]
unsafe fn hand_back_activation() {
    use windows_sys::Win32::UI::WindowsAndMessaging::{GetForegroundWindow, SetForegroundWindow};
    // Used once, whatever happens below: a target kept after this could be a
    // window the user has since left (for another app, which our hook never
    // sees), and a later chain would hand activation back to it.
    let target = HAND_BACK_TARGET.swap(0, std::sync::atomic::Ordering::Relaxed) as *mut std::ffi::c_void;
    HAND_BACK_SOURCE.store(0, std::sync::atomic::Ordering::Relaxed);
    if target.is_null() {
        return;
    }
    let fg = GetForegroundWindow();
    if fg.is_null() || counts_as_seen(user_can_see(fg), is_unasked(fg), false) || is_promoting(fg) || !is_own_window(fg) {
        return; // a window the user can see (or is about to) has it; leave it
    }
    if !user_can_see(target) {
        return;
    }
    let ok = SetForegroundWindow(target) != 0;
    tracing::info!(
        "[focus-restore] handed activation back from invisible {:p} to {:p} ok={}",
        fg, target, ok,
    );
}

/// Top-level windows minimized now, so a later restore can be told from a resize.
#[cfg(target_os = "windows")]
static MINIMIZED: std::sync::LazyLock<std::sync::Mutex<std::collections::HashSet<usize>>> =
    std::sync::LazyLock::new(Default::default);

/// Subclass a top-level window's WndProc to report activation (`WM_ACTIVATE`,
/// `WM_ACTIVATEAPP`) and the window being shown or restored to the window's
/// input owner (`crate::input_owner::windows`), which gives the keyboard back to
/// the user's selection after CEF's own activation handling. Also hands
/// activation back from an invisible pool window (`invisible_activation`).
///
/// SAFE on the main CEF Views window: this hook passes every message through
/// to the original WndProc, except a mouse side button's `WM_APPCOMMAND`.
///
/// Idempotent: re-calling on an already-hooked HWND is a no-op.
#[cfg(target_os = "windows")]
pub(crate) unsafe fn install_top_level_focus_restore_hook(
    hwnd: *mut std::ffi::c_void,
    state: &std::sync::Arc<crate::state::AppState>,
) {
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        CallWindowProcW, DefWindowProcW, PostMessageW, SetWindowLongPtrW, GWLP_WNDPROC, WM_ACTIVATE,
        WM_ACTIVATEAPP, WM_SHOWWINDOW, WM_SIZE,
    };

    crate::input_owner::windows::set_state(state);

    const WA_INACTIVE: u32 = 0;

    unsafe extern "system" fn wndproc_hook(
        hwnd: *mut std::ffi::c_void,
        msg: u32,
        wparam: usize,
        lparam: isize,
    ) -> isize {
        if msg == WM_AGENTMUX_HAND_BACK_ACTIVATION {
            hand_back_activation();
            return 0;
        }
        if msg == WM_ACTIVATE {
            // The low word of wParam is the activation state; the high word
            // is the minimized-state flag, which we don't care about.
            let activation_state = (wparam & 0xFFFF) as u32;
            if activation_state != WA_INACTIVE {
                // An invisible window (a pool window) must not keep
                // activation; see `invisible_activation`. lParam is the
                // window losing activation (null if it is on another thread).
                let previous = lparam as *mut std::ffi::c_void;
                let remembered =
                    HAND_BACK_TARGET.load(std::sync::atomic::Ordering::Relaxed) != 0;
                const WA_CLICKACTIVE: u32 = 2;
                let by_click = activation_state == WA_CLICKACTIVE;
                if by_click {
                    asked_for(hwnd);
                }
                let seen = counts_as_seen(user_can_see(hwnd), is_unasked(hwnd), by_click);
                match invisible_activation(
                    seen || is_promoting(hwnd),
                    // Any window the user can see, ours or another app's: a
                    // refill that took focus from another app should give it
                    // back too. Safe because the target is used once and
                    // hand_back_activation re-checks the foreground first.
                    previous != hwnd && counts_as_seen(user_can_see(previous), is_unasked(previous), false),
                    remembered,
                ) {
                    InvisibleActivation::Forget => {
                        HAND_BACK_TARGET.store(0, std::sync::atomic::Ordering::Relaxed);
                        HAND_BACK_SOURCE.store(0, std::sync::atomic::Ordering::Relaxed);
                    }
                    InvisibleActivation::HandBackToPrevious => {
                        HAND_BACK_TARGET
                            .store(previous as usize, std::sync::atomic::Ordering::Relaxed);
                        HAND_BACK_SOURCE.store(hwnd as usize, std::sync::atomic::Ordering::Relaxed);
                        PostMessageW(hwnd, WM_AGENTMUX_HAND_BACK_ACTIVATION, 0, 0);
                        tracing::info!(
                            "[focus-restore] invisible {:p} activated, took it from {:p}; handing back",
                            hwnd, previous,
                        );
                    }
                    InvisibleActivation::HandBackToRemembered => {
                        HAND_BACK_SOURCE.store(hwnd as usize, std::sync::atomic::Ordering::Relaxed);
                        PostMessageW(hwnd, WM_AGENTMUX_HAND_BACK_ACTIVATION, 0, 0);
                    }
                    InvisibleActivation::Nothing => {}
                }
                // The input owner re-applies the selection. Its effects are
                // posted, so they run after CEF's own activation handling below,
                // which would otherwise take focus straight back.
                crate::input_owner::windows::window_activation(hwnd, true, seen);
            } else {
                crate::input_owner::windows::window_activation(hwnd, false, true);
            }
        }
        // The app came to the foreground or left it (sent to each of its
        // top-level windows). A window activated in the background earlier may
        // get no second WM_ACTIVATE when it comes forward; this tells the input
        // owner then.
        if msg == WM_ACTIVATEAPP {
            crate::input_owner::windows::app_activation(hwnd, wparam != 0, user_can_see(hwnd));
        }

        // Shown, or restored from minimized: the window's panes are raised again
        // above its own child windows, so a visible pane takes its wheel.
        if msg == WM_SHOWWINDOW && wparam != 0 {
            crate::input_owner::windows::window_shown(hwnd);
        }
        if msg == WM_SIZE {
            const SIZE_RESTORED: usize = 0;
            const SIZE_MINIMIZED: usize = 1;
            const SIZE_MAXIMIZED: usize = 2;
            let key = hwnd as usize;
            if wparam == SIZE_MINIMIZED {
                if let Ok(mut set) = MINIMIZED.lock() {
                    set.insert(key);
                }
            } else if wparam == SIZE_RESTORED || wparam == SIZE_MAXIMIZED {
                let was_minimized = MINIMIZED.lock().map(|mut set| set.remove(&key)).unwrap_or(false);
                if was_minimized {
                    crate::input_owner::windows::window_shown(hwnd);
                }
            }
        }

        // Explorer (re)created this window's taskbar button — e.g. after an
        // Explorer restart — and dropped any overlay badge with it. Replay
        // the current attention badge (SPEC_OS_NOTIFICATIONS_SYSTEM_2026_09_24
        // Phase 4). Observe-only, like WM_ACTIVATE above.
        if msg != 0 && msg == crate::commands::taskbar_attention::taskbar_button_created_msg() {
            crate::commands::taskbar_attention::reapply(hwnd as isize);
        }
        if msg == windows_sys::Win32::UI::WindowsAndMessaging::WM_NCDESTROY {
            crate::commands::taskbar_attention::forget(hwnd as isize);
        }

        // A mouse side button nothing below handled: Windows turns it into
        // WM_APPCOMMAND, and Chromium would navigate the app's own page. The
        // frontend gets it as a `side-button` event (its DOM listener and
        // this one share a debounce). A keyboard's browser keys pass through.
        if msg == windows_sys::Win32::UI::WindowsAndMessaging::WM_APPCOMMAND {
            use crate::side_buttons::{ctrl_down, decode_appcommand, emit};
            if let Some((button, true)) = decode_appcommand(lparam) {
                if let Some(state) = crate::input_owner::windows::app_state() {
                    if let Some(window) = state.label_for_hwnd(hwnd) {
                        emit(&state, &window, button, ctrl_down(), "appcommand", None);
                    }
                }
                return 1;
            }
        }

        // ALWAYS pass through. We observe WM_ACTIVATE; CEF still owns it.
        // On WM_NCDESTROY, take the entry out as we read it (HWND-reuse
        // safety, same discipline as CLOSE_ROUTING_WNDPROCS): Windows can
        // hand this HWND value to a later window, and a stale entry would
        // make install_top_level_focus_restore_hook skip that window. The
        // original WndProc still gets this last message below.
        let is_ncdestroy = msg == windows_sys::Win32::UI::WindowsAndMessaging::WM_NCDESTROY;
        let original = FOCUS_RESTORE_WNDPROCS
            .lock()
            .ok()
            .and_then(|mut m| {
                if is_ncdestroy {
                    m.remove(&(hwnd as usize))
                } else {
                    m.get(&(hwnd as usize)).copied()
                }
            })
            .unwrap_or(0);
        if is_ncdestroy {
            // A dead window can't be handed activation back to, and a hand-back
            // posted by a window that died first will never run: drop the
            // pending target in both cases, so a later chain can't use it.
            let key = hwnd as usize;
            let relaxed = std::sync::atomic::Ordering::Relaxed;
            if HAND_BACK_TARGET.load(relaxed) == key || HAND_BACK_SOURCE.load(relaxed) == key {
                HAND_BACK_TARGET.store(0, relaxed);
                HAND_BACK_SOURCE.store(0, relaxed);
            }
        }
        if original != 0 {
            CallWindowProcW(Some(std::mem::transmute(original)), hwnd, msg, wparam, lparam)
        } else {
            DefWindowProcW(hwnd, msg, wparam, lparam)
        }
    }

    let already_hooked = FOCUS_RESTORE_WNDPROCS
        .lock()
        .ok()
        .map(|m| m.contains_key(&(hwnd as usize)))
        .unwrap_or(false);
    if already_hooked {
        return;
    }
    let original = SetWindowLongPtrW(hwnd, GWLP_WNDPROC, wndproc_hook as *const () as isize);
    if original != 0 {
        if let Ok(mut map) = FOCUS_RESTORE_WNDPROCS.lock() {
            map.insert(hwnd as usize, original);
        }
        tracing::info!(
            "[focus-restore] installed WM_ACTIVATE observer on top-level HWND {:p}",
            hwnd,
        );
        // An activation before this hook was never seen.
        crate::input_owner::windows::window_hooked(hwnd);
    } else {
        tracing::warn!(
            "[focus-restore] SetWindowLongPtrW returned 0 for HWND {:p} — hook not installed",
            hwnd,
        );
    }
}

/// Original WndProc table for the floater cascade hook.
/// Module-level so `floater_cascade_wndproc` (an `extern "system" fn`) can
/// access it — inner-function statics are not in scope for nested
/// `extern fn` items.
#[cfg(target_os = "windows")]
static FLOATER_CASCADE_ORIGINALS: std::sync::LazyLock<
    std::sync::Mutex<std::collections::HashMap<usize, isize>>,
> = std::sync::LazyLock::new(|| std::sync::Mutex::new(std::collections::HashMap::new()));

/// Cascade hook body — module-level so it can reference module-level statics.
#[cfg(target_os = "windows")]
unsafe extern "system" fn floater_cascade_wndproc(
    hwnd: *mut std::ffi::c_void,
    msg: u32,
    wparam: usize,
    lparam: isize,
) -> isize {
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        CallWindowProcW, DefWindowProcW, WM_DESTROY,
    };

    // FLOATER INDEPENDENCE (supersedes the issue #1560 cascade): a floating
    // pane is now a fully independent top-level window. Closing, minimizing,
    // restoring, or activating a FullInstance window must NOT touch its
    // floaters — the OS already z-orders unowned top-level windows on its own,
    // and a floater torn from one window can be redocked into another, so no
    // window "owns" a floater's lifecycle. The previous WM_ACTIVATE z-order /
    // WM_SIZE hide-show / WM_DESTROY close-cascade handlers are removed.
    //
    // Two bugs they caused: (1) WM_DESTROY cascade-closed any floater whose
    // parent matched OR was parent==0, so closing one window killed unrelated
    // floaters; (2) that surprise close destroyed the block under an in-flight
    // tear-off, which then jammed the drag session and broke tear-off entirely.
    //
    // The subclass itself is kept ONLY as a pure observer-passthrough that
    // self-prunes FLOATER_CASCADE_ORIGINALS on WM_DESTROY (HWND-reuse safety).

    // Always pass through — we observe only, never short-circuit.
    let original = FLOATER_CASCADE_ORIGINALS
        .lock()
        .ok()
        .and_then(|m| m.get(&(hwnd as usize)).copied())
        .unwrap_or(0);
    let result = if original != 0 {
        CallWindowProcW(Some(std::mem::transmute(original)), hwnd, msg, wparam, lparam)
    } else {
        DefWindowProcW(hwnd, msg, wparam, lparam)
    };

    // Prune the map AFTER passthrough so the original proc receives WM_DESTROY.
    // Without this, Windows HWND reuse could make install_main_window_floater_cascade_hook
    // see already_hooked=true for a new window that happens to get the same HWND value.
    if msg == WM_DESTROY {
        if let Ok(mut m) = FLOATER_CASCADE_ORIGINALS.lock() {
            m.remove(&(hwnd as usize));
        }
    }

    result
}

/// Subclass a FullInstance window's WndProc. Historically (issue #1560) this
/// cascaded lifecycle events to floaters; that behavior was removed in favour of
/// FULL FLOATER INDEPENDENCE — a window's activate/minimize/restore/close must
/// NOT touch its floaters (see the FLOATER INDEPENDENCE note in
/// `floater_cascade_wndproc`). The subclass is retained ONLY as a pure
/// observer-passthrough that self-prunes `FLOATER_CASCADE_ORIGINALS` on
/// `WM_DESTROY` (HWND-reuse safety); it no longer acts on any floater.
///
/// Idempotent: re-calling on an already-hooked HWND is a no-op.
#[cfg(target_os = "windows")]
pub(crate) unsafe fn install_main_window_floater_cascade_hook(
    hwnd: *mut std::ffi::c_void,
) {
    use windows_sys::Win32::UI::WindowsAndMessaging::{SetWindowLongPtrW, GWLP_WNDPROC};

    let already_hooked = FLOATER_CASCADE_ORIGINALS
        .lock()
        .ok()
        .map(|m| m.contains_key(&(hwnd as usize)))
        .unwrap_or(false);
    if already_hooked {
        return;
    }

    let original = SetWindowLongPtrW(
        hwnd,
        GWLP_WNDPROC,
        floater_cascade_wndproc as *const () as isize,
    );
    if original != 0 {
        if let Ok(mut m) = FLOATER_CASCADE_ORIGINALS.lock() {
            m.insert(hwnd as usize, original);
        }
        tracing::info!(
            "[floater-cascade] installed cascade hook on FullInstance HWND {:p}",
            hwnd,
        );
    } else {
        tracing::warn!(
            "[floater-cascade] SetWindowLongPtrW returned 0 for {:p} — cascade not installed",
            hwnd,
        );
    }
}

/// Per-HWND entry for the window-edge-resize hook: original WndProc,
/// install-time window label (fallback for event routing), and whether a
/// `windowresize:begin` has been emitted for the in-progress size loop.
#[cfg(target_os = "windows")]
struct WindowEdgeResizeHookEntry {
    original: isize,
    install_label: String,
    session_began: bool,
    /// Whether Shift was held at the last `WM_SIZING` tick of this size loop.
    /// A tick is only sent to the page while Shift is held or on the tick it
    /// is released (`should_send_resize_tick`).
    last_tick_shift: bool,
    /// The window's `(top, bottom)` in PHYSICAL px as of the start of the
    /// current native size loop, captured lazily on its first `WM_SIZING`
    /// tick and cleared on `WM_EXITSIZEMOVE`.
    ///
    /// Needed to back OUT of a vertical snap: once
    /// `window_snap::snap_vertical_fill` has moved the non-dragged edge to
    /// the work-area edge, nothing would ever move it back (a native resize
    /// only ever moves the edge under the cursor), so dragging away from the
    /// screen edge would leave it stranded. See
    /// `window_snap::unsnap_restore_opposite_edge`.
    session_origin_top_bottom: Option<(i32, i32)>,
}

/// Map of top-level HWND -> hook entry for the Shift+window-edge-resize
/// subclass (`install_window_edge_resize_hook`). Self-prunes on
/// WM_NCDESTROY (HWND-reuse safety, same discipline as
/// `CLOSE_ROUTING_WNDPROCS`).
#[cfg(target_os = "windows")]
static WINDOW_EDGE_RESIZE_WNDPROCS: std::sync::LazyLock<
    std::sync::Mutex<std::collections::HashMap<usize, WindowEdgeResizeHookEntry>>,
> = std::sync::LazyLock::new(|| std::sync::Mutex::new(std::collections::HashMap::new()));

/// Handle to host AppState for the static window-edge-resize wndproc (same
/// pattern as `close_routing_app_state`). Set on first
/// `install_window_edge_resize_hook` call.
#[cfg(target_os = "windows")]
fn window_edge_resize_app_state() -> &'static std::sync::OnceLock<std::sync::Arc<crate::state::AppState>> {
    static S: std::sync::OnceLock<std::sync::Arc<crate::state::AppState>> = std::sync::OnceLock::new();
    &S
}

/// Emit one `windowresize:*` event to THIS window's top-level renderer.
/// The label is resolved fresh from the HWND (`AppState::label_for_hwnd`)
/// so a promoted pool window routes correctly even if its registered label
/// changed after install; falls back to the install-time label.
#[cfg(target_os = "windows")]
fn emit_window_edge_resize_event(
    hwnd: *mut std::ffi::c_void,
    install_label: &str,
    event: &str,
    payload: &serde_json::Value,
) {
    let Some(state) = window_edge_resize_app_state().get() else {
        return;
    };
    let label = state
        .label_for_hwnd(hwnd)
        .unwrap_or_else(|| install_label.to_string());
    crate::events::emit_event_to_window(state, &label, event, payload);
}

/// Whether a `WM_SIZING` tick goes to the page as `windowresize:tick`.
///
/// The page (`frontend/layout/lib/windowEdgeResize.ts`) only acts on a tick
/// while Shift is held, plus the one tick where Shift is released (to fall
/// back to proportional scaling). Every other tick used to cost the renderer
/// an `ExecuteJavaScript` task and a forced layout on every frame of a plain
/// window drag (ANALYSIS_WINDOW_RESIZE_REPAINT_LAG_2026_10_06.md §3.4, R4).
#[cfg(target_os = "windows")]
fn should_send_resize_tick(shift_held: bool, shift_held_last_tick: bool) -> bool {
    shift_held || shift_held_last_tick
}

/// The window `hwnd` has its new size (CEF has handled its `WM_SIZE`): move its
/// shown child-window browser panes now, in this UI-thread turn, instead of when
/// the page has laid out and sent their rects. A busy page takes frames to do
/// that, and the panes trail the chrome around them (`bounds::follow_window_resize`).
/// Not for a window with Views panes, which wait for the page's rects.
fn follow_window_size(hwnd: *mut std::ffi::c_void) {
    let install_label = WINDOW_EDGE_RESIZE_WNDPROCS
        .lock()
        .ok()
        .and_then(|m| m.get(&(hwnd as usize)).map(|e| e.install_label.clone()));
    let state = window_edge_resize_app_state().get();
    let Some(label) = state.and_then(|state| state.label_for_hwnd(hwnd)).or(install_label) else { return };
    let views = state.map_or_else(crate::pane_backend::views, |state| crate::pane_backend::window_is_views(state, &label));
    if !views {
        crate::browser_panes::bounds::follow_window_resize(state, &label);
    }
}

/// Window-edge-resize hook body — observes the native size loop and
/// forwards it to the renderer so Shift+window-edge resize can feed the
/// entire delta to the edge pane(s):
///
/// - `WM_SIZING` — carries the dragged edge verbatim in `wParam`
///   (`WMSZ_*`). First tick of a loop emits `windowresize:begin {}` (begin
///   is lazy here rather than on `WM_ENTERSIZEMOVE`, which also fires for
///   plain window MOVES — a move must not open a resize session). Every
///   tick then samples `GetAsyncKeyState(VK_SHIFT)` (precedent:
///   `commands/drag.rs::get_mouse_button_state`) and emits
///   `windowresize:tick { edge, shiftHeld }`, so Shift can be
///   pressed/released mid-resize and the renderer mode follows live.
/// - `WM_EXITSIZEMOVE` — emits `windowresize:end {}` iff a begin was sent.
/// - `WM_SIZE` — after CEF has the new size, moves the window's shown browser
///   panes ahead of the page (`bounds::follow_window_resize`).
///
/// The renderer computes the pixel delta itself from its own container
/// rect (no coordinates are forwarded — that sidesteps every
/// physical-px/DPR/zoom unit question).
///
/// **No longer a pure observer for `WM_SIZING`.** As of
/// `SPEC_WINDOW_SNAP_MAXIMIZE_2026_09_04.md` §3 this hook also implements
/// Chrome-style border-drag vertical snap by CLAMPING the proposed rect
/// (`lParam`) when a top/bottom drag lands near the monitor's work-area
/// edge — the documented `WM_SIZING` contract explicitly allows the handler
/// to adjust that rect, and it is the only per-tick point during a NATIVE
/// resize loop where the app can influence the outcome. Every message still
/// always reaches the original WndProc; the clamp is applied to the rect
/// AFTER that passthrough (see the call site for why that order).
///
/// Windows' own Snap Assist does not fire for this window because it is a
/// CEF Views *frameless* window (`AgentMuxWindowDelegate::is_frameless`),
/// which hands non-client behavior to Chromium's internal
/// `HWNDMessageHandler` — hence re-implementing the gesture here.
///
/// Specs: `docs/specs/SPEC_RESIZE_DEFAULT_FLIP_AND_WINDOW_EDGE_SHIFT_2026_08_26.md` §3.4
/// (the observer half), `docs/specs/SPEC_WINDOW_SNAP_MAXIMIZE_2026_09_04.md` §3
/// (the snap clamp).
#[cfg(target_os = "windows")]
unsafe extern "system" fn window_edge_resize_wndproc(
    hwnd: *mut std::ffi::c_void,
    msg: u32,
    wparam: usize,
    lparam: isize,
) -> isize {
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, VK_SHIFT};
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        CallWindowProcW, DefWindowProcW, WM_EXITSIZEMOVE, WM_NCDESTROY, WM_SIZE, WM_SIZING,
    };

    if msg == WM_SIZING {
        // WMSZ_* — the dragged edge/corner, verbatim from the OS.
        let edge = match wparam {
            1 => "left",        // WMSZ_LEFT
            2 => "right",       // WMSZ_RIGHT
            3 => "top",         // WMSZ_TOP
            4 => "topleft",     // WMSZ_TOPLEFT
            5 => "topright",    // WMSZ_TOPRIGHT
            6 => "bottom",      // WMSZ_BOTTOM
            7 => "bottomleft",  // WMSZ_BOTTOMLEFT
            8 => "bottomright", // WMSZ_BOTTOMRIGHT
            _ => "",
        };
        if !edge.is_empty() {
            // Read/update session state under the lock, emit AFTER releasing
            // it (same discipline as tear_off_hook's handle_mouse_move).
            let shift_held = (GetAsyncKeyState(VK_SHIFT as i32) as u16 & 0x8000) != 0;
            let session = WINDOW_EDGE_RESIZE_WNDPROCS.lock().ok().and_then(|mut m| {
                m.get_mut(&(hwnd as usize)).map(|entry| {
                    let first_tick = !entry.session_began;
                    entry.session_began = true;
                    let send_tick = should_send_resize_tick(shift_held, entry.last_tick_shift);
                    entry.last_tick_shift = shift_held;
                    (entry.install_label.clone(), first_tick, send_tick)
                })
            });
            if let Some((install_label, first_tick, send_tick)) = session {
                if first_tick {
                    emit_window_edge_resize_event(
                        hwnd,
                        &install_label,
                        "windowresize:begin",
                        &serde_json::json!({}),
                    );
                }
                if send_tick {
                    emit_window_edge_resize_event(
                        hwnd,
                        &install_label,
                        "windowresize:tick",
                        &serde_json::json!({ "edge": edge, "shiftHeld": shift_held }),
                    );
                }
            }
        }
    } else if msg == WM_EXITSIZEMOVE {
        let ended = WINDOW_EDGE_RESIZE_WNDPROCS.lock().ok().and_then(|mut m| {
            m.get_mut(&(hwnd as usize)).and_then(|entry| {
                // Always drop the snap origin — this loop is over either way,
                // and a stale origin leaking into the NEXT drag would restore
                // an edge to a rect that no longer exists. Cleared outside the
                // session_began branch because a plain move loop never sets
                // that flag but must still not leave state behind.
                entry.session_origin_top_bottom = None;
                entry.last_tick_shift = false;
                if entry.session_began {
                    entry.session_began = false;
                    Some(entry.install_label.clone())
                } else {
                    None // plain move loop — no session, nothing to end
                }
            })
        });
        if let Some(install_label) = ended {
            emit_window_edge_resize_event(
                hwnd,
                &install_label,
                "windowresize:end",
                &serde_json::json!({}),
            );
        }
    }

    // ALWAYS pass through — CEF still owns every message (the WM_SIZING
    // rect clamp below adjusts the result, it never swallows the message).
    let original = WINDOW_EDGE_RESIZE_WNDPROCS
        .lock()
        .ok()
        .and_then(|m| m.get(&(hwnd as usize)).map(|e| e.original))
        .unwrap_or(0);
    let mut result = if original != 0 {
        CallWindowProcW(Some(std::mem::transmute(original)), hwnd, msg, wparam, lparam)
    } else {
        DefWindowProcW(hwnd, msg, wparam, lparam)
    };

    // Chrome-style border-drag vertical snap (SPEC_WINDOW_SNAP_MAXIMIZE §3).
    //
    // Applied AFTER the passthrough, deliberately: Chromium's own WM_SIZING
    // handling may rewrite the proposed rect (min-size and aspect-ratio
    // constraints live there), so clamping BEFORE would let it silently
    // discard the snap. Clamping after makes this the final word for the
    // vertical axis only. The clamp can only ever move an edge by at most
    // SNAP_THRESHOLD_PX, so it cannot push the window under Chromium's
    // minimum height in any realistic configuration.
    if msg == WM_SIZING && !lparam_is_null(lparam) {
        if let Some(edge) = crate::client::window_snap::vertical_edge_for_wmsz(wparam) {
            let rect = lparam as *mut windows_sys::Win32::Foundation::RECT;
            let proposed = *rect;
            // Remember where this drag STARTED so a snap can be backed out of
            // (see `session_origin_top_bottom`). Captured lazily from the
            // live window rect on the first tick rather than from
            // WM_ENTERSIZEMOVE: the window hasn't been resized yet at this
            // point, so GetWindowRect is still the pre-drag geometry, and
            // this doesn't depend on ENTERSIZEMOVE arriving at all.
            let origin = {
                let mut guard = WINDOW_EDGE_RESIZE_WNDPROCS.lock().ok();
                let entry = guard.as_mut().and_then(|m| m.get_mut(&(hwnd as usize)));
                entry.and_then(|e| {
                    if e.session_origin_top_bottom.is_none() {
                        let mut live: windows_sys::Win32::Foundation::RECT = std::mem::zeroed();
                        if windows_sys::Win32::UI::WindowsAndMessaging::GetWindowRect(
                            hwnd, &mut live,
                        ) != 0
                        {
                            e.session_origin_top_bottom = Some((live.top, live.bottom));
                        }
                    }
                    e.session_origin_top_bottom
                })
            };
            if let Some((work_top, work_bottom)) = work_area_vertical_for_drag(&proposed) {
                let adjusted = crate::client::window_snap::snap_vertical_fill(
                    edge,
                    proposed.top,
                    proposed.bottom,
                    work_top,
                    work_bottom,
                    crate::client::window_snap::SNAP_THRESHOLD_PX,
                )
                .or_else(|| {
                    // Not (or no longer) in the snap zone. If an earlier tick
                    // of THIS drag snapped, put the non-dragged edge back
                    // where it started; otherwise this is a no-op.
                    origin.and_then(|(origin_top, origin_bottom)| {
                        crate::client::window_snap::unsnap_restore_opposite_edge(
                            edge,
                            proposed.top,
                            proposed.bottom,
                            origin_top,
                            origin_bottom,
                        )
                    })
                });
                if let Some((top, bottom)) = adjusted {
                    // Vertical axis ONLY — left/right are untouched by
                    // construction, which is what keeps this a vertical snap
                    // rather than an accidental maximize.
                    (*rect).top = top;
                    (*rect).bottom = bottom;
                    // TRUE = "the application processed this message" (and
                    // adjusted the rect), per WM_SIZING's contract.
                    result = 1;
                }
            }
        }
    }

    // Not for a minimize, which has no size to follow.
    const SIZE_MINIMIZED: usize = 1;
    if msg == WM_SIZE && wparam != SIZE_MINIMIZED {
        follow_window_size(hwnd);
    }

    // Prune AFTER passthrough so the original proc still receives
    // WM_NCDESTROY (HWND-reuse safety, same as close_routing_wndproc).
    if msg == WM_NCDESTROY {
        if let Ok(mut m) = WINDOW_EDGE_RESIZE_WNDPROCS.lock() {
            m.remove(&(hwnd as usize));
        }
    }

    result
}

#[cfg(target_os = "windows")]
fn lparam_is_null(lparam: isize) -> bool {
    lparam == 0
}

/// Work-area top/bottom (PHYSICAL px) of the monitor to snap against during
/// a `WM_SIZING` border drag.
///
/// Resolved from the **cursor**, not from the rect. An earlier version keyed
/// off the rect's center, which picks the wrong monitor whenever a window
/// straddles two side-by-side displays with different work areas: the center
/// can still be on monitor A while the edge being dragged is already over
/// monitor B, so the clamp would fill against A's geometry (reagentx P2).
/// Using a corner instead is no better — during a top-edge drag the top
/// corner is the very point crossing the screen boundary, so it flips to the
/// monitor *above* exactly when the snap should engage.
///
/// The cursor sidesteps both: it is physically on the edge being dragged, it
/// is unambiguous when the window spans monitors, and it is what Windows
/// itself uses to decide snap targets — which also makes this consistent
/// with the drag-to-top gesture, whose zone detection is cursor-based for
/// the same reason.
///
/// Falls back to the rect's center if the cursor can't be read, so a
/// GetCursorPos failure degrades to the old behavior rather than disabling
/// the snap.
///
/// Deliberately does NOT use `app::monitor::get_monitor_work_area` — that
/// helper converts to DIP for CEF's `Window::set_bounds`, while `WM_SIZING`
/// rects are physical px. Mixing the two is the unit-confusion bug class
/// called out in `client::window_snap`'s doc comment.
#[cfg(target_os = "windows")]
unsafe fn work_area_vertical_for_drag(
    rect: &windows_sys::Win32::Foundation::RECT,
) -> Option<(i32, i32)> {
    use windows_sys::Win32::Foundation::POINT;
    use windows_sys::Win32::Graphics::Gdi::{
        GetMonitorInfoW, MonitorFromPoint, MONITORINFO, MONITOR_DEFAULTTONEAREST,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::GetCursorPos;

    let mut probe = POINT { x: 0, y: 0 };
    if GetCursorPos(&mut probe) == 0 {
        probe = POINT {
            x: rect.left + (rect.right - rect.left) / 2,
            y: rect.top + (rect.bottom - rect.top) / 2,
        };
    }
    let hmonitor = MonitorFromPoint(probe, MONITOR_DEFAULTTONEAREST);
    if hmonitor.is_null() {
        return None;
    }
    let mut info: MONITORINFO = std::mem::zeroed();
    info.cbSize = std::mem::size_of::<MONITORINFO>() as u32;
    if GetMonitorInfoW(hmonitor, &mut info) == 0 {
        return None;
    }
    Some((info.rcWork.top, info.rcWork.bottom))
}

/// Subclass a top-level window's WndProc to observe the native size loop
/// (`WM_SIZING` / `WM_EXITSIZEMOVE`) and forward `windowresize:*` events to
/// the renderer — the host half of Shift+window-edge resize (see
/// `window_edge_resize_wndproc` for the message flow and the spec pointer).
///
/// Installed from `on_after_created` (UI thread — the thread that owns the
/// window, per Win32 subclassing rules) on every top-level non-popup
/// window, `main` included: unlike close routing this hook never
/// short-circuits a message, so it is safe on main. Idempotent per HWND.
/// Coexists with the other subclasses in any order: each hook records and
/// chains to whatever wndproc it displaced.
#[cfg(target_os = "windows")]
pub(crate) unsafe fn install_window_edge_resize_hook(
    state: &std::sync::Arc<crate::state::AppState>,
    hwnd: *mut std::ffi::c_void,
    label: &str,
) {
    use windows_sys::Win32::UI::WindowsAndMessaging::{SetWindowLongPtrW, GWLP_WNDPROC};

    let _ = window_edge_resize_app_state().set(state.clone());

    let already_hooked = WINDOW_EDGE_RESIZE_WNDPROCS
        .lock()
        .ok()
        .map(|m| m.contains_key(&(hwnd as usize)))
        .unwrap_or(false);
    if already_hooked {
        return;
    }

    let original = SetWindowLongPtrW(
        hwnd,
        GWLP_WNDPROC,
        window_edge_resize_wndproc as *const () as isize,
    );
    if original != 0 {
        if let Ok(mut m) = WINDOW_EDGE_RESIZE_WNDPROCS.lock() {
            m.insert(
                hwnd as usize,
                WindowEdgeResizeHookEntry {
                    original,
                    install_label: label.to_string(),
                    session_began: false,
                    last_tick_shift: false,
                    session_origin_top_bottom: None,
                },
            );
        }
        tracing::info!(
            "[window-edge-resize] installed WM_SIZING observer on HWND {:p} label={}",
            hwnd, label,
        );
    } else {
        tracing::warn!(
            "[window-edge-resize] SetWindowLongPtrW returned 0 for HWND {:p} label={} — hook not installed",
            hwnd, label,
        );
    }
}

/// Hide the given top-level HWND from the Windows taskbar via
/// `ITaskbarList::DeleteTab`. The window remains fully usable — Alt-Tab still
/// finds it, it takes focus, repaints, etc. — but the shell paints no taskbar
/// button for it regardless of the user's "Combine taskbar buttons" setting.
///
/// Used only for `WindowKind::Subwindow` top-level windows. Must be called
/// once the HWND exists (post-`on_after_created`) and re-applied on the
/// `TaskbarCreated` broadcast after Explorer restarts.
///
/// Same primitive Electron uses in `NativeWindowViews::SetSkipTaskbar`
/// (`shell/browser/native_window_views.cc`).
#[cfg(target_os = "windows")]
pub(super) unsafe fn skip_taskbar(hwnd: *mut std::ffi::c_void) {
    use windows_sys::Win32::System::Com::{CoCreateInstance, CLSCTX_INPROC_SERVER};
    use windows_sys::core::GUID;

    // CLSID_TaskbarList
    const CLSID_TASKBAR_LIST: GUID = GUID {
        data1: 0x56FDF344,
        data2: 0xFD6D,
        data3: 0x11D0,
        data4: [0x95, 0x8A, 0x00, 0x60, 0x97, 0xC9, 0xA0, 0x90],
    };
    // IID_ITaskbarList
    const IID_TASKBAR_LIST: GUID = GUID {
        data1: 0x56FDF342,
        data2: 0xFD6D,
        data3: 0x11D0,
        data4: [0x95, 0x8A, 0x00, 0x60, 0x97, 0xC9, 0xA0, 0x90],
    };

    // Hand-rolled vtable — `windows-sys` doesn't expose `ITaskbarList` types
    // at this feature level, and pulling in the full `windows` crate for one
    // COM interface is overkill.
    #[repr(C)]
    struct ITaskbarList {
        lp_vtbl: *const ITaskbarListVtbl,
    }
    #[repr(C)]
    struct ITaskbarListVtbl {
        query_interface: unsafe extern "system" fn(*mut ITaskbarList, *const GUID, *mut *mut core::ffi::c_void) -> i32,
        add_ref: unsafe extern "system" fn(*mut ITaskbarList) -> u32,
        release: unsafe extern "system" fn(*mut ITaskbarList) -> u32,
        hr_init: unsafe extern "system" fn(*mut ITaskbarList) -> i32,
        add_tab: unsafe extern "system" fn(*mut ITaskbarList, *mut core::ffi::c_void) -> i32,
        delete_tab: unsafe extern "system" fn(*mut ITaskbarList, *mut core::ffi::c_void) -> i32,
        activate_tab: unsafe extern "system" fn(*mut ITaskbarList, *mut core::ffi::c_void) -> i32,
        set_active_alt: unsafe extern "system" fn(*mut ITaskbarList, *mut core::ffi::c_void) -> i32,
    }

    let mut tbl: *mut ITaskbarList = std::ptr::null_mut();
    let hr = CoCreateInstance(
        &CLSID_TASKBAR_LIST as *const GUID,
        std::ptr::null_mut(),
        CLSCTX_INPROC_SERVER,
        &IID_TASKBAR_LIST as *const GUID,
        &mut tbl as *mut _ as *mut _,
    );
    if hr < 0 || tbl.is_null() {
        tracing::warn!("[skip_taskbar] CoCreateInstance(TaskbarList) failed: hr=0x{:x}", hr);
        return;
    }

    let vtbl = &*(*tbl).lp_vtbl;
    let hr = (vtbl.hr_init)(tbl);
    if hr < 0 {
        tracing::warn!("[skip_taskbar] HrInit failed: hr=0x{:x}", hr);
        (vtbl.release)(tbl);
        return;
    }
    let hr = (vtbl.delete_tab)(tbl, hwnd);
    if hr < 0 {
        tracing::warn!("[skip_taskbar] DeleteTab failed: hr=0x{:x}", hr);
    } else {
        tracing::info!("[skip_taskbar] hid HWND {:p} from taskbar", hwnd);
    }
    (vtbl.release)(tbl);
}

/// Map of top-level HWND -> (original WndProc, window label) for the
/// OS-close-routing subclass (task #30). Module-level so the `extern
/// "system"` hook body can reach it. Self-prunes on WM_NCDESTROY
/// (HWND-reuse safety, same discipline as `FLOATER_CASCADE_ORIGINALS`).
#[cfg(target_os = "windows")]
static CLOSE_ROUTING_WNDPROCS: std::sync::LazyLock<
    std::sync::Mutex<std::collections::HashMap<usize, (isize, String)>>,
> = std::sync::LazyLock::new(|| std::sync::Mutex::new(std::collections::HashMap::new()));

/// Handle to host AppState for the static close-routing wndproc (same
/// pattern as `wrr/win_event.rs` — the OS calls a fixed-shape `extern
/// "system" fn`, so AppState has to be reachable through a static).
/// Set on first `install_window_close_routing_hook` call.
#[cfg(target_os = "windows")]
fn close_routing_app_state() -> &'static std::sync::OnceLock<std::sync::Arc<crate::state::AppState>> {
    static S: std::sync::OnceLock<std::sync::Arc<crate::state::AppState>> = std::sync::OnceLock::new();
    &S
}

/// Close-routing hook body — module-level so it can reference the
/// module-level statics above.
#[cfg(target_os = "windows")]
unsafe extern "system" fn close_routing_wndproc(
    hwnd: *mut std::ffi::c_void,
    msg: u32,
    wparam: usize,
    lparam: isize,
) -> isize {
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        CallWindowProcW, DefWindowProcW, WM_CLOSE, WM_NCDESTROY,
    };

    // task #30 — OS-level closes (Alt+F4, taskbar right-click Close, any
    // external PostMessage(WM_CLOSE)) deliver WM_CLOSE straight to the
    // Views wndproc, which on CEF 148 parks the browser (can_close ->
    // try_close_browser, no on_before_close) with NO srv cleanup — the
    // same defect class `close_window_by_label` had (#2087), via the OS
    // entry point. Swallow WM_CLOSE for a routable `window-*` label and
    // hand the close to `CloseWindowTask` (demote + imperative srv cleanup
    // + park-and-blank fallbacks) — the exact routing `close_window` /
    // `close_window_by_label` use. Alt+F4 (WM_SYSCOMMAND/SC_CLOSE) also
    // funnels here: DefWindowProc turns it into a WM_CLOSE to this same
    // window, which this arm then sees.
    //
    // Not routable (browser gone / never registered) -> pass through to
    // the original proc, same as those handlers' own fallback: a close
    // that cannot resolve a browser cannot run the cleanup either way.
    //
    // No recursion risk: `CloseWindowTask` completes the close via
    // `close_browser(1)` + native `DestroyWindow` (WM_DESTROY, never
    // WM_CLOSE) on the destroy path, and via offscreen parking (no close
    // message at all) on the demote path.
    if msg == WM_CLOSE {
        let label = CLOSE_ROUTING_WNDPROCS
            .lock()
            .ok()
            .and_then(|m| m.get(&(hwnd as usize)).map(|(_, l)| l.clone()));
        if let (Some(label), Some(state)) = (label, close_routing_app_state().get()) {
            if crate::commands::window::should_route_close_through_task(
                &label,
                state.get_browser(&label).is_some(),
            ) {
                // The window's page is asked first: it warns when the close stops working agents.
                if crate::commands::window::close_ask::os_close(state, &label) == crate::commands::window::close_ask::OsClose::Ask {
                    return 0; // swallowed — the page closes the window, or the request times out
                }
                tracing::info!(
                    "[close-routing] WM_CLOSE on HWND {:p} label={} — rerouting through CloseWindowTask",
                    hwnd, label,
                );
                crate::launcher_ipc::report_window_closed(label.clone());
                crate::ui_tasks::post_close_window(state, &label);
                return 0; // swallowed — CloseWindowTask owns this close now
            }
            tracing::info!(
                "[close-routing] WM_CLOSE on HWND {:p} label={} not routable (no registered browser) — passing through",
                hwnd, label,
            );
        }
    }

    let original = CLOSE_ROUTING_WNDPROCS
        .lock()
        .ok()
        .and_then(|m| m.get(&(hwnd as usize)).map(|(o, _)| *o))
        .unwrap_or(0);
    let result = if original != 0 {
        CallWindowProcW(Some(std::mem::transmute(original)), hwnd, msg, wparam, lparam)
    } else {
        DefWindowProcW(hwnd, msg, wparam, lparam)
    };

    // Prune AFTER passthrough so the original proc still receives
    // WM_NCDESTROY. Without this, Windows HWND reuse could make a later
    // install see already_hooked=true (or worse, a stale LABEL) for a new
    // window that got the same HWND value.
    if msg == WM_NCDESTROY {
        if let Ok(mut m) = CLOSE_ROUTING_WNDPROCS.lock() {
            m.remove(&(hwnd as usize));
        }
    }

    result
}

/// Subclass a SECONDARY `window-*` top-level so OS-level WM_CLOSE routes
/// through `CloseWindowTask` instead of CEF Views' park-the-browser path —
/// see `close_routing_wndproc` for the defect this closes (task #30).
///
/// MUST NOT be installed on "main": main's OS-close feeds the tuned WRR
/// last-window quit sequence (Pillar 2), which owns process shutdown.
/// The caller gates on the label; this function additionally refuses
/// non-`window-*` labels as a belt-and-suspenders guard.
///
/// Installed from `on_after_created` (UI thread — the thread that owns the
/// window, per Win32 subclassing rules). Idempotent per HWND. Coexists
/// with the focus-restore subclass in either order: each hook records and
/// chains to whatever wndproc it displaced.
#[cfg(target_os = "windows")]
pub(crate) unsafe fn install_window_close_routing_hook(
    state: &std::sync::Arc<crate::state::AppState>,
    hwnd: *mut std::ffi::c_void,
    label: &str,
) {
    use windows_sys::Win32::UI::WindowsAndMessaging::{SetWindowLongPtrW, GWLP_WNDPROC};

    if !crate::browser_pane::window_label::classify(label).is_window() {
        tracing::warn!(
            "[close-routing] refusing to install on non-window-* label={} — caller gate broken?",
            label,
        );
        return;
    }
    let _ = close_routing_app_state().set(state.clone());

    let already_hooked = CLOSE_ROUTING_WNDPROCS
        .lock()
        .ok()
        .map(|m| m.contains_key(&(hwnd as usize)))
        .unwrap_or(false);
    if already_hooked {
        return;
    }

    let original = SetWindowLongPtrW(
        hwnd,
        GWLP_WNDPROC,
        close_routing_wndproc as *const () as isize,
    );
    if original != 0 {
        if let Ok(mut m) = CLOSE_ROUTING_WNDPROCS.lock() {
            m.insert(hwnd as usize, (original, label.to_string()));
        }
        tracing::info!(
            "[close-routing] installed WM_CLOSE routing hook on HWND {:p} label={}",
            hwnd, label,
        );
    } else {
        tracing::warn!(
            "[close-routing] SetWindowLongPtrW returned 0 for HWND {:p} label={} — hook not installed",
            hwnd, label,
        );
    }
}

// ---------------------------------------------------------------------------
// OS session-end (shutdown / restart / logoff) snapshot flush
// SPEC_CONTINUOUS_SESSION_PERSISTENCE_2026_09_08.md Phase 0
// ---------------------------------------------------------------------------

/// Original wndprocs for HWNDs carrying the session-end hook.
#[cfg(target_os = "windows")]
static SESSION_END_WNDPROCS: std::sync::LazyLock<
    std::sync::Mutex<std::collections::HashMap<usize, isize>>,
> = std::sync::LazyLock::new(|| std::sync::Mutex::new(std::collections::HashMap::new()));

/// AppState reachable from the fixed-shape `extern "system"` wndproc — same
/// static-handoff pattern `close_routing_app_state` already uses, for the same
/// reason (the OS calls a fixed-shape function pointer, so state cannot be
/// captured).
#[cfg(target_os = "windows")]
fn session_end_app_state() -> &'static std::sync::OnceLock<std::sync::Arc<crate::state::AppState>> {
    static S: std::sync::OnceLock<std::sync::Arc<crate::state::AppState>> =
        std::sync::OnceLock::new();
    &S
}

/// Whether *any* flush attempt for the current shutdown round has already
/// succeeded. Checked before every attempt in either phase below: once
/// true, neither phase tries again.
#[cfg(target_os = "windows")]
static SESSION_END_SUCCEEDED: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);

/// Whether the query-phase (`WM_QUERYENDSESSION`) attempt has been made for
/// the shutdown round currently in progress -- regardless of outcome.
///
/// `WM_QUERYENDSESSION` arrives once per top-level window, so with a main
/// window plus Subwindows/pool windows it could otherwise trigger several
/// concurrent flush attempts for what is still the SAME round. Codex P1 on
/// #3106's fix-of-a-fix: an earlier version of this hook reset a single
/// shared latch on any failure, which meant a failed flush on window A's
/// query message left the latch open for window B's query message to also
/// attempt one -- with several windows, a slow-or-unreachable srv could burn
/// N sequential 1.5s timeouts inside the query phase alone, risking Windows
/// terminating the process before the round even reaches `WM_ENDSESSION`,
/// the phase that's actually meant to be the retry. Query-phase dedup and
/// end-session-phase dedup are now tracked separately (see
/// `SESSION_END_RETRY_ATTEMPTED` below) so the two phases combined make at
/// most one attempt each -- never one attempt per window.
#[cfg(target_os = "windows")]
static SESSION_END_QUERY_ATTEMPTED: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);

/// Whether the end-session-phase (`WM_ENDSESSION` wParam TRUE) retry has
/// been made for the current round -- the same per-phase dedup as
/// `SESSION_END_QUERY_ATTEMPTED` above, kept as a separate flag because the
/// two phases must each get their own independent one-shot budget.
#[cfg(target_os = "windows")]
static SESSION_END_RETRY_ATTEMPTED: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);

/// Make at most one flush attempt for `phase_attempted`, and only if no
/// attempt in either phase has already succeeded this round.
/// `phase_attempted` is `SESSION_END_QUERY_ATTEMPTED` or
/// `SESSION_END_RETRY_ATTEMPTED` depending on which message is calling -- each
/// phase gets its own one-shot budget, so this never runs more than twice
/// total per shutdown round (once per phase), regardless of window count.
#[cfg(target_os = "windows")]
fn flush_session_snapshot_once(
    reason: &str,
    phase_attempted: &'static std::sync::atomic::AtomicBool,
) {
    use std::sync::atomic::Ordering;

    if SESSION_END_SUCCEEDED.load(Ordering::SeqCst) {
        return;
    }

    // compare_exchange rather than load-then-store: session-end messages can
    // reach several top-level windows, and a double attempt within the same
    // phase burns budget we do not have.
    if phase_attempted
        .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
        .is_err()
    {
        return;
    }

    let Some(state) = session_end_app_state().get() else {
        tracing::warn!(
            "[session-flush] no AppState registered -- cannot flush on {}",
            reason
        );
        return;
    };

    tracing::info!(
        "[session-flush] OS session ending ({}) -- flushing snapshot",
        reason
    );
    // Same accessors the close path uses (`on_before_close` in
    // `lifecycle.rs`): both are behind mutexes, so clone out before the
    // blocking call rather than holding a lock across it during shutdown.
    let web_endpoint = state.backend_endpoints.lock().web_endpoint.clone();
    let auth_key = state.auth_key.lock().clone();
    // No list of open windows here: an OS shutdown is no quit, so no start after it forgets the rows left out.
    let saved = super::helpers::backend_save_session_snapshot(&web_endpoint, &auth_key, false, None);

    if saved {
        SESSION_END_SUCCEEDED.store(true, Ordering::SeqCst);
    }
    // On failure, deliberately NOT re-armed here: `phase_attempted` staying
    // true is what caps THIS phase at exactly one attempt across every
    // window. The retry lives in the other phase (WM_ENDSESSION after a
    // failed WM_QUERYENDSESSION), not in re-running this same phase again.
}

#[cfg(target_os = "windows")]
unsafe extern "system" fn session_end_wndproc(
    hwnd: *mut std::ffi::c_void,
    msg: u32,
    wparam: usize,
    lparam: isize,
) -> isize {
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        CallWindowProcW, DefWindowProcW, WM_ENDSESSION, WM_NCDESTROY, WM_QUERYENDSESSION,
    };

    // WM_QUERYENDSESSION: the OS is ASKING whether it may shut down. Flush
    // here and not only on WM_ENDSESSION, because this is the roomier of the
    // two -- WM_ENDSESSION can be followed by termination almost immediately.
    //
    // Never return 0 from this arm: that vetoes the shutdown, which is not
    // ours to decide, and `ShutdownBlockReasonCreate` is the sanctioned way to
    // ask for more time if a save ever genuinely needs it. Passing through
    // lets CEF/Views see the message and DefWindowProc supply the TRUE.
    //
    // The shutdown may still be cancelled afterwards (another app vetoes, or
    // the user backs out) -- WM_ENDSESSION wParam FALSE below resets all three
    // flags for exactly that case, so a later retry in this process gets its
    // own fresh one-attempt-per-phase budget rather than finding both phases
    // already marked attempted from the cancelled round.
    if msg == WM_QUERYENDSESSION {
        flush_session_snapshot_once("WM_QUERYENDSESSION", &SESSION_END_QUERY_ATTEMPTED);
    }

    // WM_ENDSESSION with wParam TRUE means the session really is ending. Kept
    // as a second, independent-budget trigger because not every shutdown path
    // is guaranteed to deliver a query round first, and because the query
    // phase may have failed -- `flush_session_snapshot_once` itself checks
    // `SESSION_END_SUCCEEDED` first, so this is a genuine no-op (not a wasted
    // network call) once the query phase already landed.
    //
    // wParam FALSE means the reverse: this shutdown attempt was cancelled
    // (another app vetoed, or the user backed out) -- the "may still be
    // cancelled afterwards" case the WM_QUERYENDSESSION comment above already
    // names. Reset all three flags here: shutdown can be retried later in the
    // same process, state can drift between the cancelled attempt and the
    // real one, and stale "already attempted" markers would silently skip
    // the flush that actually matters, defeating the whole point of this
    // hook.
    if msg == WM_ENDSESSION {
        if wparam != 0 {
            flush_session_snapshot_once("WM_ENDSESSION", &SESSION_END_RETRY_ATTEMPTED);
        } else {
            use std::sync::atomic::Ordering;
            SESSION_END_QUERY_ATTEMPTED.store(false, Ordering::SeqCst);
            SESSION_END_RETRY_ATTEMPTED.store(false, Ordering::SeqCst);
            SESSION_END_SUCCEEDED.store(false, Ordering::SeqCst);
        }
    }

    let original = SESSION_END_WNDPROCS
        .lock()
        .ok()
        .and_then(|m| m.get(&(hwnd as usize)).copied())
        .unwrap_or(0);
    let result = if original != 0 {
        CallWindowProcW(
            Some(std::mem::transmute(original)),
            hwnd,
            msg,
            wparam,
            lparam,
        )
    } else {
        DefWindowProcW(hwnd, msg, wparam, lparam)
    };

    // Prune AFTER passthrough so the original proc still receives
    // WM_NCDESTROY — same ordering requirement, and same HWND-reuse hazard,
    // that the close-routing hook documents above.
    if msg == WM_NCDESTROY {
        if let Ok(mut m) = SESSION_END_WNDPROCS.lock() {
            m.remove(&(hwnd as usize));
        }
    }

    result
}

/// Subclass a top-level HWND so an OS shutdown flushes the session snapshot.
///
/// `SPEC_CONTINUOUS_SESSION_PERSISTENCE_2026_09_08.md` Phase 0. Windows sends
/// session-end messages per top-level window, and which one arrives first is
/// not ours to predict — so install on every top-level (`main` and Subwindows
/// alike). The flush itself is deduplicated, so extra install sites cost
/// nothing.
///
/// Idempotent: re-calling on an already-hooked HWND is a no-op.
#[cfg(target_os = "windows")]
pub(crate) unsafe fn install_session_end_hook(
    state: &std::sync::Arc<crate::state::AppState>,
    hwnd: *mut std::ffi::c_void,
) {
    use windows_sys::Win32::UI::WindowsAndMessaging::{SetWindowLongPtrW, GWLP_WNDPROC};

    let _ = session_end_app_state().set(state.clone());

    if let Ok(m) = SESSION_END_WNDPROCS.lock() {
        if m.contains_key(&(hwnd as usize)) {
            return;
        }
    }

    let original = SetWindowLongPtrW(hwnd, GWLP_WNDPROC, session_end_wndproc as *const () as isize);
    if original == 0 {
        tracing::warn!(
            "[session-flush] SetWindowLongPtrW returned 0 for HWND {:p} — hook not installed",
            hwnd
        );
        return;
    }
    if let Ok(mut m) = SESSION_END_WNDPROCS.lock() {
        m.insert(hwnd as usize, original);
    }
}

#[cfg(test)]
mod invisible_activation_tests {
    use super::{counts_as_seen, invisible_activation, InvisibleActivation};

    #[test]
    fn an_agents_floater_takes_the_foreground_only_when_the_person_clicks_it() {
        assert!(!counts_as_seen(true, true, false), "its own activation while it is created is handed back");
        assert!(counts_as_seen(true, true, true));
        assert!(counts_as_seen(true, false, false), "any other window the person can see keeps it");
        assert!(!counts_as_seen(false, false, true));
    }

    #[test]
    fn a_window_the_user_can_see_keeps_activation_and_clears_any_target() {
        assert_eq!(invisible_activation(true, true, true), InvisibleActivation::Forget);
        assert_eq!(invisible_activation(true, false, false), InvisibleActivation::Forget);
    }

    #[test]
    fn an_invisible_pool_window_hands_activation_back_to_the_window_it_took_it_from() {
        assert_eq!(invisible_activation(false, true, false), InvisibleActivation::HandBackToPrevious);
        // A newer visible previous window wins over an older remembered one.
        assert_eq!(invisible_activation(false, true, true), InvisibleActivation::HandBackToPrevious);
    }

    #[test]
    fn a_chain_of_pool_windows_hands_back_to_the_first_window_remembered() {
        assert_eq!(invisible_activation(false, false, true), InvisibleActivation::HandBackToRemembered);
    }

    #[test]
    fn nothing_to_hand_back_to_when_activation_came_from_another_app() {
        assert_eq!(invisible_activation(false, false, false), InvisibleActivation::Nothing);
    }
}

#[cfg(all(test, target_os = "windows"))]
mod resize_tick_tests {
    use super::should_send_resize_tick;

    #[test]
    fn a_plain_drag_sends_no_ticks() {
        assert!(!should_send_resize_tick(false, false));
    }

    #[test]
    fn ticks_go_while_shift_is_held() {
        assert!(should_send_resize_tick(true, false));
        assert!(should_send_resize_tick(true, true));
    }

    #[test]
    fn the_release_tick_still_goes() {
        assert!(should_send_resize_tick(false, true));
    }
}
