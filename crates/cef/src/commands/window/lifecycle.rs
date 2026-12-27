// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// Window lifecycle commands + HWND resolution helpers for the CEF host.
//
// First carve of the `commands::window` modularization
// (ANALYSIS_LARGE_FILE_MODULARIZATION_CANDIDATES_2026_05_28,
// Plan 1). Holds the close path, the per-label top-level-HWND resolver,
// the EnumWindows fallbacks, and the per-label HWND cache capture —
// everything that answers "which OS window does this label map to, and
// how do we close it." The motion / chrome / transparency / meta /
// creation handlers stay in `mod.rs` (later carves).
//
// `resolve_own_window_hwnd` and `find_all_own_windows` are `pub(super)`: they
// are consumed by the motion / transparency handlers that still live in
// `mod.rs`. `close_window` / `close_window_by_label` are `pub` (dispatched
// by ipc.rs); `find_own_top_level_window` / `capture_hwnd_for_label` are
// `pub(crate)` (browser_pane, client, backend resolve them as
// `commands::window::<name>`). All but the two cross-platform close
// handlers are Windows-only.

use std::sync::Arc;

use crate::state::AppState;

// Both traits are needed by the Windows-only resolver/capture fns below
// (`Browser::host` needs ImplBrowser; `BrowserHost::window_handle` needs
// ImplBrowserHost). cfg-gated so non-Windows builds — where those fns
// compile out — don't see an unused import.
#[cfg(target_os = "windows")]
use cef::{ImplBrowser, ImplBrowserHost};

/// The srv window ids of the windows this host has open, for the session record a quit or a shutdown saves: srv leaves a
/// row it holds that is not among them out of the record, so a floating pane's window or a window whose close never
/// reached srv is not brought back as a window of its own (#50374). `None` when the host cannot say, and then srv saves
/// every row it holds: no window open, or one of them has not registered its id yet.
pub(crate) fn open_window_ids(state: &AppState) -> Option<Vec<String>> {
    let labels = {
        let st = state.host_state.lock();
        crate::reducer::live_user_window_labels(&st)
    };
    let registered = state.shadow_backend_window_ids.lock();
    ids_of(&labels, |label| registered.get(label).cloned())
}

/// The id of each label, or `None` when there is no label or any has no id.
fn ids_of(labels: &[String], id_of: impl Fn(&str) -> Option<String>) -> Option<Vec<String>> {
    if labels.is_empty() {
        return None;
    }
    labels.iter().map(|label| id_of(label)).collect()
}

#[cfg(test)]
mod open_window_ids_tests {
    use super::ids_of;

    #[test]
    fn every_open_window_with_an_id_is_listed() {
        let labels = vec!["main".to_string(), "window-2".to_string()];
        let ids = ids_of(&labels, |l| Some(format!("id-{l}")));
        assert_eq!(ids, Some(vec!["id-main".to_string(), "id-window-2".to_string()]));
    }

    #[test]
    fn a_window_that_has_not_registered_its_id_means_the_host_cannot_say() {
        let labels = vec!["main".to_string(), "window-2".to_string()];
        assert_eq!(ids_of(&labels, |l| (l == "main").then(|| "id-main".to_string())), None);
        assert_eq!(ids_of(&[], |_| Some("x".to_string())), None);
    }
}

/// Saves every window as a quit's, before any of them closes: each close deletes its workspace, and srv on its own
/// keeps only the last window's (`session_windows.rs` in srv). Blocking, bounded by the helper's 1.5 s; a failure only
/// means srv falls back to saving the last window as before. Returns the open user windows' labels.
pub(crate) fn save_windows_for_quit(state: &Arc<AppState>) -> Vec<String> {
    let labels: Vec<String> = {
        let st = state.host_state.lock();
        crate::reducer::live_user_window_labels(&st)
    };
    if !labels.is_empty() {
        let web_endpoint = state.backend_endpoints.lock().web_endpoint.clone();
        let auth_key = state.auth_key.lock().clone();
        if let Some(rows) = crate::client::backend_get_client_window_ids(&web_endpoint, &auth_key) {
            super::window_count_log::note_quit(rows.len(), labels.len());
        }
        crate::client::backend_save_session_snapshot(&web_endpoint, &auth_key, true, open_window_ids(state).as_deref());
    }
    labels
}

/// Explicit, user-initiated application quit — issue #2977 Workstream 1, the
/// tray's "Quit AgentMux" item.
///
/// **Why this cannot go through the ordinary last-window path.** Background-
/// service mode (`AGENTMUX_BACKGROUND_SERVICE`, PR #2983) makes
/// `should_begin_drain` refuse to arm a `LastWindowClosed` drain — that is the
/// entire point of the mode, and it also makes the launcher's
/// `Event::HostShouldQuit` a no-op, since the host's orphan reconciler routes
/// through that same verdict. So a background-mode instance has no automatic
/// route to quitting, by design; an explicit request needs one that bypasses
/// the gate rather than fighting it.
///
/// `QuitReason::LauncherRequested` is exactly that route, and this is its
/// first production use. As documented on `should_begin_drain`, the
/// `LauncherRequested`/`External` reasons are dispatched *straight* to
/// `handle_begin_drain` and never consult `should_begin_drain`, so the
/// background-service gate cannot suppress them.
///
/// **Order matters, and composes with the Stage-2 gates rather than working
/// around them.** Draining is flipped FIRST, then every live user window is
/// closed. Each window then runs its normal `on_before_close` (so
/// `backend_close_window` still tells srv to clean up its
/// window/workspace/tabs — a quit that skipped that would leak rows and
/// resurrect ghost windows on next launch). Because `QuitState` is already
/// `Draining` by the time the last one closes, both Stage-2 gates —
/// `client::lifecycle::is_last_window_close` and WRR's
/// `should_quit_on_last_window`, which each require `draining` — fire
/// normally. Nothing here special-cases the quit; it just supplies the drain
/// decision those gates were already waiting for.
///
/// Runs on the IPC thread (see `promote_pool_window`'s own note that the
/// promote path runs there, not on the UI thread). The drain flip is done
/// synchronously here because it only needs the `host_state` lock; the CEF
/// window work — pool cascade and per-window closes — is posted, because that
/// genuinely is UI-thread-only.
pub fn quit_app(state: &Arc<AppState>) -> Result<serde_json::Value, String> {
    // 1. Flip QuitState -> Draining{LauncherRequested} FIRST, synchronously,
    //    on this thread. `BeginDrain` is a pure reducer arm — it only needs
    //    the `host_state` lock, not the UI thread — and doing it here rather
    //    than inside the posted task is what makes step 2 gapless.
    //
    //    ORDERING IS LOAD-BEARING (ReAgent P1 on PR #2996). Posting the flip
    //    and then snapshotting left a hole: a creation that had already
    //    queued its `CreateWindowTask` on the UI thread would run BEFORE the
    //    posted drain task, so it registered while `quit_state` was still
    //    `Running` — not flagged by `should_close_on_arrival`, and not in the
    //    snapshot either, because it had not registered when the snapshot was
    //    taken. An explicit Quit could silently leave that window open.
    //
    //    Flipping first closes it by construction: registration
    //    (`handle_register_browser`) and this flip both go through the same
    //    `host_state` mutex, so every user window is on exactly one side of
    //    it — already registered (and therefore in step 2's snapshot), or
    //    registering later (and therefore flagged for close-on-arrival).
    //    There is no interval where a window is neither.
    state.host_dispatch(crate::reducer::HostCommand::BeginDrain {
        reason: crate::state::QuitReason::LauncherRequested,
    });
    // A quit is not background mode's rest: the launcher hears so before any window closes, and the last close arms
    // its teardown backstop as any quit's does.
    crate::launcher_ipc::report_background_service_enabled(false);

    // 2. Snapshot AFTER the flip — see above for why the order matters.
    let labels = save_windows_for_quit(state);

    tracing::warn!(
        target: "wrr",
        window_count = labels.len(),
        "[quit] explicit quit requested (tray/launcher) — drained with LauncherRequested"
    );

    // 3. Cascade-close the warm pool and re-run the Stage-2 gate. Posted:
    //    that part IS UI-thread-only. Its own `BeginDrain` is idempotent
    //    (`handle_begin_drain` returns early when not `Running`), so
    //    re-dispatching after step 1 is a no-op.
    //
    //    This also completes the quit when there are no user windows at all
    //    (background-service mode resting at zero — the case the tray exists
    //    for): `BeginDrainCascadeTask` ends in `reevaluate_last_window_quit`,
    //    which is why that re-check lives inside it.
    let mut drain = crate::ui_tasks::BeginDrainCascadeTask::new(
        state.clone(),
        crate::state::QuitReason::LauncherRequested,
    );
    cef::post_task(cef::ThreadId::UI, Some(&mut drain));

    // 4. Close the user's windows.
    for label in &labels {
        crate::ui_tasks::post_close_window(state, label);
    }

    Ok(serde_json::json!({ "closing": labels.len() }))
}

/// `close_window`, `hide_floater` (a closing floater is hidden before its teardown), and `close_request_seen`: the page's word that it got an OS close's request
/// ([`super::close_ask`]). Its own close, when it makes one, is a `close_window`.
pub fn close_command(cmd: &str, state: &Arc<AppState>, args: &serde_json::Value) -> Result<serde_json::Value, String> {
    if cmd == "close_request_seen" {
        return Ok(super::close_ask::seen(args));
    }
    if cmd == "hide_floater" {
        return super::hide_floater(state, args);
    }
    close_window(state, args)
}

/// Close the window. Args: optional `{ "label": string }`; defaults to "main".
/// Routes by label via `resolve_own_window_hwnd` — without that the floater
/// (owned, drawn above its owner in Z-order) would always swallow the
/// close because `find_own_top_level_window` returns the topmost-Z
/// visible top-level of the process.
pub fn close_window(state: &Arc<AppState>, args: &serde_json::Value) -> Result<serde_json::Value, String> {
    let label = args.get("label").and_then(|v| v.as_str()).unwrap_or("main");
    // Decided: whatever this close runs into on its way is not asked about again.
    super::close_ask::approve(label);

    // Report the logical window-close to the launcher so the frontend's window
    // count ("(N)" next to the version) decrements. `on_before_close` — the only
    // other caller of `report_window_closed` — does NOT fire on a CEF Views
    // recycle-on-close (the window hides, the browser is reused), so without
    // this the count goes stale (Discussion #1680, sibling of #1676). The
    // launcher pairs WindowClosed with WindowOpened and no-ops unknown/
    // already-removed labels, so an extra report (if on_before_close DOES fire,
    // e.g. a real destroy) is harmless. Skip browser-pane-* — same gate as
    // on_before_close (client/mod.rs).
    if !crate::browser_pane::label::is_pane_label(label) {
        crate::launcher_ipc::report_window_closed(label.to_string());
    }

    // Close via the registered browser's CefWindow (post_close_window →
    // CloseWindowTask → window.close()) when one exists — reliable for the CEF
    // *Views* main window, whose window_handle() is NULL on Win32 so the old
    // WM_CLOSE-to-resolved-HWND path posted to a fragile EnumWindows guess that
    // hid the frame without closing the browser (on_before_close never fired →
    // host never quit → orphaned process tree). Fall back to WM_CLOSE-by-HWND
    // only for labels with no registered browser (e.g. a floating-pane outer
    // popup HWND tracked only in the window_hwnds cache). See Discussion #1680.
    if state.get_browser(label).is_some() {
        crate::ui_tasks::post_close_window(state, label);
        return Ok(serde_json::Value::Null);
    }

    #[cfg(target_os = "windows")]
    unsafe {
        use windows_sys::Win32::UI::WindowsAndMessaging::{PostMessageW, WM_CLOSE};
        // Only the label's own window: with none left, the close is already done.
        if let Some(hwnd) = resolve_own_window_hwnd(state, label) {
            PostMessageW(hwnd, WM_CLOSE, 0, 0);
        }
    }
    #[cfg(not(target_os = "windows"))]
    crate::ui_tasks::post_close_window(state, label);
    let _ = (state, label);
    Ok(serde_json::Value::Null)
}

/// Close a specific window by label. Used by the tear-off Phase 4
/// merge path: after the candidate window pulls the dragged tab into
/// its own workspace via MoveTabToWorkspace, the dragged window is
/// empty and should be destroyed. `window-*` labels with a registered
/// browser route through `CloseWindowTask` (same gate as `close_window`
/// above); everything else posts WM_CLOSE on Win32 / uses the UI-thread
/// close task on other platforms.
pub fn close_window_by_label(
    state: &Arc<AppState>,
    args: &serde_json::Value,
) -> Result<serde_json::Value, String> {
    let label = args
        .get("label")
        .and_then(|v| v.as_str())
        .ok_or_else(|| "missing label".to_string())?
        .to_string();
    // Decided: a floating pane's `WM_CLOSE` below is not asked about.
    super::close_ask::approve(&label);

    // task #29 round 2 (Client.windowids leak): a `window-*` label with a
    // registered browser MUST take `CloseWindowTask`, the same routing
    // `close_window` uses — a raw WM_CLOSE goes back through Views'
    // wndproc, which on CEF 148 parks the browser (rounds 2–5 evidence,
    // retro-window-lifecycle-leak-2026-07-04) without ever firing
    // `on_before_close`, so the imperative srv cleanup
    // (`demote_srv_cleanup` → CloseWindow → delete_workspace cascade)
    // never runs: the window's srv window/workspace/tab rows and its
    // `Client.windowids` entry leak forever, and the window can't be
    // demoted back into the warm pool either. Live-reproduced on 0.53.0:
    // closing a promoted pool window through this path left its srv
    // window_id orphaned (windowids count never returned to baseline)
    // and a subsequent `close_window` on the same label no-oped because
    // the browser was already parked.
    //
    // Floaters (`floating-*`) deliberately keep the WM_CLOSE path: their
    // outer-popup wndproc completes on_before_close via the #1957
    // owned-popup DestroyWindow mechanism (see floating_pane.rs, which
    // also documents why routing floaters here would be wrong — the
    // GA_ROOT walk lands on MAIN for them).
    // As in `close_window`: the launcher hears now, so the window count, a floater's chip and its row go with the
    // window. `on_before_close` reports it again, seconds later for a floater on macOS and Linux, and the launcher
    // ignores that one.
    if reports_close_at_once(&label) {
        crate::launcher_ipc::report_window_closed(label.clone());
    }
    if should_route_close_through_task(&label, state.get_browser(&label).is_some()) {
        crate::ui_tasks::post_close_window(state, &label);
        return Ok(serde_json::Value::Null);
    }

    #[cfg(target_os = "windows")]
    unsafe {
        use windows_sys::Win32::UI::WindowsAndMessaging::{PostMessageW, WM_CLOSE};
        // Route through resolve_own_window_hwnd so we hit the cached OUTER
        // top-level HWND. The reducer registry returns CEF's inner
        // WS_CHILD for `set_as_child` browsers (and for floaters our
        // outer popup HWND is only in the cache), so going straight to
        // `host.window_handle()` would WM_CLOSE the embedded child —
        // after a redock that leaves the outer popup as an empty shell.
        //
        // A label with no window left is closed already, and that is an Ok:
        // a redock closes its floating window twice on purpose
        // (floater-close.ts), and the second close can find it gone. It
        // must never land on another window.
        if let Some(hwnd) = resolve_own_window_hwnd(state, &label) {
            PostMessageW(hwnd, WM_CLOSE, 0, 0);
        }
        Ok(serde_json::Value::Null)
    }

    #[cfg(not(target_os = "windows"))]
    {
        crate::ui_tasks::post_close_window(state, &label);
        Ok(serde_json::Value::Null)
    }
}

/// Resolve a top-level HWND for the given label. Prefer the reducer
/// registry (`state.get_browser(label)` → host → window_handle → walk
/// to root) over the process-wide `find_own_top_level_window` fallback.
///
/// Why the label matters: `find_own_top_level_window` does an
/// `EnumWindows` and returns the *first* visible top-level of the
/// current process. Z-order puts **owned** windows ABOVE their owner,
/// so as soon as a floating-pane window exists, every label-less
/// `get/set_window_position` call (e.g. the main window's
/// `useWindowDrag`) accidentally targets the floater — dragging the
/// main window moves the floater instead.
///
/// `GetAncestor(hwnd, GA_ROOT)` guard handles the case where CEF
/// returns the embedded browser's WS_CHILD HWND rather than our
/// outer top-level — without it, `SetWindowPos` would only shift the
/// child within its parent, not move the outer floater.
/// Class name of the floating-pane outer HWND
/// (`crates/cef/src/floating_pane.rs::CLASS_NAME`). Kept in sync so
/// `find_main_window` can EnumWindows-skip floaters when CEF Views
/// hides the main window's HWND.
// Use floater_class_name() (not a const) so both files agree on the
// runtime-suffixed name that embeds AGENTMUX_IPC_HASH (I5 invariant).
#[cfg(target_os = "windows")]
#[inline(always)]
fn floating_pane_class_name() -> &'static str {
    crate::floating_pane::floater_class_name()
}

/// X-coordinate threshold (in screen px) below which a top-level window is
/// treated as an off-screen warm-pool member, not a real user window.
///
/// Unpromoted pool windows are created at `POOL_OFFSCREEN_X` = -32000
/// (`window_pool.rs`) and stay there until promoted — but they remain
/// `IsWindowVisible`, so the EnumWindows-based fallbacks below would
/// otherwise enumerate one and bind `"main"` to a window the user can't
/// see. Drags and closes then act on the hidden pool window instead of the
/// visible one (root cause of the "window won't drag" regression: every
/// `set_window_position` faithfully moved an off-screen pool window). A
/// failed drag can nudge the parked window a few hundred px before the bind
/// is fixed, so we test against a generous threshold rather than the exact
/// parking coordinate. No real monitor origin is anywhere near -20000
/// (even a 4K monitor left of primary sits at ~-3840).
#[cfg(target_os = "windows")]
const OFFSCREEN_POOL_THRESHOLD_X: i32 = -20000;

/// True if `hwnd` is parked at the warm-pool's off-screen position (see
/// `OFFSCREEN_POOL_THRESHOLD_X`). Used by both `find_main_window` and the
/// `capture_hwnd_for_label` fallback to refuse binding an on-screen label
/// to a hidden pool window. On `GetWindowRect` failure we return `false`
/// (can't prove it's a pool window — don't skip).
#[cfg(target_os = "windows")]
unsafe fn is_offscreen_pool_window(hwnd: *mut std::ffi::c_void) -> bool {
    use windows_sys::Win32::Foundation::RECT;
    use windows_sys::Win32::UI::WindowsAndMessaging::GetWindowRect;
    let mut rect: RECT = std::mem::zeroed();
    if GetWindowRect(hwnd, &mut rect) == 0 {
        return false;
    }
    rect.left < OFFSCREEN_POOL_THRESHOLD_X
}

/// Like `find_own_top_level_window` but skips floating-pane windows.
/// Used when the label points at the main window but the reducer-
/// registry path failed (CEF Views' `BrowserHost::window_handle()`
/// returns NULL on Win32 for Views-based browsers). Without the
/// skip, the floater (owned, drawn ABOVE its owner) would be
/// enumerated first and we'd target it instead.
#[cfg(target_os = "windows")]
pub unsafe fn find_main_window() -> *mut std::ffi::c_void {
    use windows_sys::Win32::System::Threading::GetCurrentProcessId;
    use windows_sys::Win32::UI::WindowsAndMessaging::*;

    let _pid = GetCurrentProcessId();
    let mut result: *mut std::ffi::c_void = std::ptr::null_mut();

    unsafe extern "system" fn enum_callback(
        hwnd: *mut std::ffi::c_void,
        lparam: isize,
    ) -> i32 {
        use windows_sys::Win32::System::Threading::GetCurrentProcessId;
        let mut window_pid: u32 = 0;
        GetWindowThreadProcessId(hwnd, &mut window_pid);
        if window_pid != GetCurrentProcessId() {
            return 1;
        }
        if IsWindowVisible(hwnd) == 0 {
            return 1;
        }
        // Read the window class name; skip if it matches the floating-
        // pane class. `GetClassNameW` writes up to `cchClassMaxCount`
        // UTF-16 code units (excluding the null terminator).
        let mut buf: [u16; 64] = [0; 64];
        let len = GetClassNameW(hwnd, buf.as_mut_ptr(), buf.len() as i32);
        if len > 0 {
            let class = String::from_utf16_lossy(&buf[..len as usize]);
            if class == floating_pane_class_name() {
                return 1;
            }
        }
        // Skip unpromoted warm-pool windows parked off-screen. They share
        // the main window's `Chrome_WidgetWin_1` class (so the class check
        // above can't catch them) and are `IsWindowVisible`, but they are
        // NOT the real promoted main window — binding to one breaks
        // drag/close. See `is_offscreen_pool_window`.
        if is_offscreen_pool_window(hwnd) {
            return 1;
        }
        let result_ptr = lparam as *mut *mut std::ffi::c_void;
        *result_ptr = hwnd;
        0
    }

    EnumWindows(Some(enum_callback), &mut result as *mut _ as isize);
    result
}

/// The window the table (`window_hwnds`) holds for a label: alive, and whether it has the floating windows' class.
#[cfg(any(target_os = "windows", test))]
#[derive(Clone, Copy)]
struct TableWindow {
    hwnd: isize,
    is_floater: bool,
}

/// Which window a command that closes, hides or moves the window of `label` may act on: the label's own, or none. Never
/// some other window of ours: a floating window's second close, after it was gone, once closed the main window.
///
/// - `floating-*`: only the window in the table, and only while it still has the floating windows' class (Windows gives a
///   closed window's handle to a new one). Not through its browser: that one's root window can be the main one.
/// - a browser pane: none. It is no window, and its browser's root is the window that shows it.
/// - any other label: the table, then its browser's root window (`browser_root`), and `main` then its own `lookup`.
#[cfg(any(target_os = "windows", test))]
fn own_window(
    label: &str,
    in_table: Option<TableWindow>,
    browser_root: impl FnOnce() -> Option<isize>,
    lookup: impl FnOnce() -> Option<isize>,
) -> Option<isize> {
    if label.starts_with("floating-") {
        return in_table.filter(|w| w.is_floater).map(|w| w.hwnd);
    }
    if crate::browser_pane::label::is_pane_label(label) {
        return None;
    }
    in_table.map(|w| w.hwnd).or_else(browser_root).or_else(|| if label == "main" { lookup() } else { None })
}

/// Whether `hwnd` has the floating windows' class.
#[cfg(target_os = "windows")]
unsafe fn has_floater_class(hwnd: *mut std::ffi::c_void) -> bool {
    use windows_sys::Win32::UI::WindowsAndMessaging::GetClassNameW;
    let mut buf: [u16; 256] = [0; 256]; // the longest a class name can be
    let len = GetClassNameW(hwnd, buf.as_mut_ptr(), buf.len() as i32);
    len > 0 && String::from_utf16_lossy(&buf[..len as usize]) == floating_pane_class_name()
}

/// [`own_window`] asked of the table, the browser registry and, for `main`, `lookup`. A dead entry leaves the table.
#[cfg(target_os = "windows")]
unsafe fn find_own_window(
    state: &Arc<AppState>,
    label: &str,
    lookup: impl FnOnce() -> Option<isize>,
) -> Option<*mut std::ffi::c_void> {
    use windows_sys::Win32::UI::WindowsAndMessaging::{GetAncestor, IsWindow, GA_ROOT};

    // The table holds the outer top-level window itself: no GA_ROOT walk (see `resolve_window_hwnd`).
    let in_table = state.window_hwnd(label).filter(|h| *h != 0).and_then(|hwnd| {
        let raw = hwnd as *mut std::ffi::c_void;
        if IsWindow(raw) == 0 {
            state.evict_window_hwnd(label);
            return None;
        }
        Some(TableWindow { hwnd, is_floater: has_floater_class(raw) })
    });
    let browser_root = || {
        let raw = state.get_browser(label)?.host()?.window_handle().0 as *mut std::ffi::c_void;
        if raw.is_null() {
            return None;
        }
        let root = GetAncestor(raw, GA_ROOT);
        let top = if root.is_null() { raw } else { root };
        (IsWindow(top) != 0).then_some(top as isize)
    };
    own_window(label, in_table, browser_root, lookup).map(|h| h as *mut std::ffi::c_void)
}

/// The window of `label` for a command that closes, hides or moves it, or `None` when it has none (any more): see
/// [`own_window`]. `main` is also looked up among our windows, as it can be in neither the table nor the registry.
#[cfg(target_os = "windows")]
pub(super) unsafe fn resolve_own_window_hwnd(state: &Arc<AppState>, label: &str) -> Option<*mut std::ffi::c_void> {
    let found = find_own_window(state, label, || {
        let main = find_main_window();
        (!main.is_null()).then_some(main as isize)
    });
    if found.is_none() {
        tracing::info!(target: "win-resolve", label = %label, "[win-resolve] the label has no window of its own");
    }
    found
}

/// Round 4 (SPEC_WINDOW_LIFECYCLE_CLOSE_RELIABILITY §4b follow-up) — the
/// STRICT subset of `resolve_window_hwnd`: the label's own window as
/// [`own_window`] picks it. Returns `None` instead of ever falling
/// back to EnumWindows, for `main` too. Callers that DESTROY the resolved window (native
/// `DestroyWindow` in `CloseWindowTask`) must use this — the EnumWindows
/// fallback returns "some top-level of ours", which for an unknown label
/// can be MAIN, and destroying main mid-session is catastrophic.
#[cfg(target_os = "windows")]
pub(crate) unsafe fn resolve_window_hwnd_strict(
    state: &Arc<AppState>,
    label: &str,
) -> Option<*mut std::ffi::c_void> {
    find_own_window(state, label, || None)
}

#[cfg(target_os = "windows")]
pub(crate) unsafe fn resolve_window_hwnd(state: &Arc<AppState>, label: &str) -> *mut std::ffi::c_void {
    use windows_sys::Win32::UI::WindowsAndMessaging::{GetAncestor, IsWindow, GA_ROOT};

    if !label.is_empty() {
        // 1. Consult the authoritative per-label HWND cache FIRST —
        //    populated by `capture_hwnd_for_label` for main / pool /
        //    tear-off windows AND by `floating_pane.rs` for our own
        //    owned-popup floaters at create time. The cache stores
        //    the actual outer top-level HWND we want to act on.
        //    We MUST NOT walk GA_ROOT on cache hits: the cached value
        //    is already the top-level we want; walking up could land
        //    on a different owner (e.g. main, for floaters owned by
        //    main) and cause `close_window_by_label` to post WM_CLOSE
        //    to the wrong window.
        //
        // Liveness guard: `capture_hwnd_for_label` has no eviction
        // path, and CEF Views can swap the outer HWND on window
        // recreate. A cache hit pointing at a dead HWND silently
        // posts WM_CLOSE into the void (broken title-bar close
        // button observed v0.39.1 → SPEC_WINDOW_HWND_CACHE_STALE_FIX_2026_05_28.md).
        // Validate via IsWindow before trusting; on stale, evict
        // and fall through to the registry/EnumWindows paths.
        let cached = state.window_hwnd(label);
        if let Some(raw_isize) = cached {
            let raw = raw_isize as *mut std::ffi::c_void;
            if !raw.is_null() {
                if IsWindow(raw) != 0 {
                    tracing::info!(
                        target: "win-resolve",
                        label = %label,
                        cache_hwnd = ?raw,
                        "[win-resolve] resolved via window_hwnds cache"
                    );
                    return raw;
                }
                tracing::warn!(
                    target: "win-resolve",
                    label = %label,
                    stale_hwnd = ?raw,
                    "[win-resolve] cache hit was stale (IsWindow=false); evicting"
                );
                state.evict_window_hwnd(label);
            }
        }

        // 2. Fall back to the CEF reducer registry. This returns
        //    `host.window_handle()` which on Win32 is usually a
        //    WS_CHILD inner HWND for `set_as_child` browsers — so we
        //    DO need GA_ROOT here to walk up to the top-level. Used
        //    when capture_hwnd_for_label hasn't run yet (very early
        //    startup) for non-floater labels.
        if let Some(browser) = state.get_browser(label) {
            if let Some(host) = browser.host() {
                let raw = host.window_handle().0 as *mut std::ffi::c_void;
                if !raw.is_null() {
                    let root = GetAncestor(raw, GA_ROOT);
                    let resolved = if root.is_null() { raw } else { root };
                    tracing::info!(
                        target: "win-resolve",
                        label = %label,
                        host_hwnd = ?raw,
                        root_hwnd = ?resolved,
                        "[win-resolve] resolved via reducer registry + GA_ROOT"
                    );
                    return resolved;
                }
            }
        }

        tracing::warn!(
            target: "win-resolve",
            label = %label,
            "[win-resolve] cache + reducer-registry both empty — using class-aware EnumWindows fallback"
        );
    }

    // 3. EnumWindows last resort. CEF Views (main window) hides its
    //    HWND behind a Views container, so this branch fires for
    //    "main" before the user has triggered the init-status path
    //    (e.g. cold-boot drag attempts). Z-order returns the floater
    //    first (owned windows draw ABOVE their owner), so for "main"
    //    we use a class-aware enumerator that skips the floating-pane
    //    window class — deterministic regardless of Z-order. For
    //    non-"main" labels with neither cache nor registry entry,
    //    plain `find_own_top_level_window` is the best we can do.
    let fallback = if label == "main" {
        find_main_window()
    } else {
        find_own_top_level_window()
    };
    tracing::info!(
        target: "win-resolve",
        label = %label,
        fallback_hwnd = ?fallback,
        "[win-resolve] class-aware EnumWindows fallback"
    );
    fallback
}

/// Find ALL visible top-level windows belonging to this process.
#[cfg(target_os = "windows")]
pub(super) fn find_all_own_windows() -> Vec<*mut std::ffi::c_void> {
    use windows_sys::Win32::UI::WindowsAndMessaging::*;

    let mut results: Vec<*mut std::ffi::c_void> = Vec::new();

    unsafe extern "system" fn enum_callback(
        hwnd: *mut std::ffi::c_void,
        lparam: isize,
    ) -> i32 {
        use windows_sys::Win32::System::Threading::GetCurrentProcessId;
        let mut window_pid: u32 = 0;
        GetWindowThreadProcessId(hwnd, &mut window_pid);
        if window_pid == GetCurrentProcessId() && IsWindowVisible(hwnd) != 0 {
            let results = &mut *(lparam as *mut Vec<*mut std::ffi::c_void>);
            results.push(hwnd);
        }
        1 // Continue
    }

    unsafe {
        EnumWindows(Some(enum_callback), &mut results as *mut _ as isize);
    }
    results
}

/// Find the top-level window belonging to this process.
/// In CEF Views mode, browser.host().window_handle() returns NULL,
/// so we enumerate windows and find ours by process ID.
///
/// ⚠️ **LABEL-LESS LAST RESORT — never call this when a window label is
/// available.** It returns the process's FIRST visible top-level, and owned
/// floater popups draw ABOVE their owner in Z-order, so once any floater
/// exists this returns the *floater*, not main. That is the root of the
/// recurring "wrong window" bug class (#1165, #1166, the 2026-05-30
/// browser-pane parent bug). Any handler that has a `label` must resolve via
/// [`resolve_own_window_hwnd`] instead. The only legitimate callers are the
/// non-"main" fallback inside `resolve_window_hwnd` and genuinely label-less
/// paths (the floater's own owner at create).
/// See P1 in docs/architecture/ARCHITECTURE_FLOATING_PANE_DOCKING_2026_05_30.md.
#[cfg(target_os = "windows")]
pub(crate) unsafe fn find_own_top_level_window() -> *mut std::ffi::c_void {
    use windows_sys::Win32::UI::WindowsAndMessaging::*;
    use windows_sys::Win32::System::Threading::GetCurrentProcessId;

    let pid = GetCurrentProcessId();
    let mut result: *mut std::ffi::c_void = std::ptr::null_mut();

    unsafe extern "system" fn enum_callback(
        hwnd: *mut std::ffi::c_void,
        lparam: isize,
    ) -> i32 {
        use windows_sys::Win32::System::Threading::GetCurrentProcessId;
        let mut window_pid: u32 = 0;
        GetWindowThreadProcessId(hwnd, &mut window_pid);
        if window_pid == GetCurrentProcessId() && IsWindowVisible(hwnd) != 0 {
            // Store the HWND in the pointer passed via lparam
            let result_ptr = lparam as *mut *mut std::ffi::c_void;
            *result_ptr = hwnd;
            return 0; // Stop enumeration
        }
        1 // Continue
    }

    let _ = pid; // Used inside callback via GetCurrentProcessId()
    EnumWindows(
        Some(enum_callback),
        &mut result as *mut _ as isize,
    );
    result
}

/// Capture and bind the HWND for `label` in the reducer's `window_hwnds`.
///
/// Called from `set_window_init_status` once the frontend signals "ready".
/// Two-pass approach:
/// 1. Fast path: `browser.host().window_handle()` — may be non-NULL by this
///    point even in CEF Views mode (window fully shown).
/// 2. Fallback: enumerate all process-owned visible HWNDs and pick the one
///    not yet registered in `window_hwnds`. Reliable because windows are
///    opened sequentially (pool windows are hidden before promotion).
#[cfg(target_os = "windows")]
pub(crate) fn capture_hwnd_for_label(state: &Arc<AppState>, label: &str) {
    // If a known-good outer HWND was already inserted by the creator
    // of this window (e.g. `floating_pane.rs` registers the outer
    // floater HWND it built via `create_popup`/CreateWindowExW),
    // DO NOT overwrite it. The fast path below uses
    // `host.window_handle()` which for `set_as_child` browsers returns
    // the CEF inner WS_CHILD HWND — replacing the outer HWND with the
    // child here breaks any IPC that needs to act on the actual
    // top-level (SetWindowPos drags the child within the parent,
    // PostMessage(WM_CLOSE) destroys the child only, etc.).
    if state.window_hwnd(label).is_some() {
        tracing::debug!(
            "[opacity] capture_hwnd_for_label: label={} already registered, preserving",
            label
        );
        return;
    }
    // Fast path.
    if let Some(browser) = state.get_browser(label) {
        if let Some(host) = browser.host() {
            let hwnd = host.window_handle();
            if !hwnd.0.is_null() {
                // `host.window_handle()` can be the CEF inner WS_CHILD (the
                // main window's Views child, or any `set_as_child` browser),
                // but the cache MUST hold the OUTER top-level frame. The cache-
                // first `resolve_window_hwnd` returns cache hits verbatim — it
                // deliberately does NOT walk GA_ROOT on a hit (that would be
                // wrong for owned floaters, whose GA_ROOT is their owner). So
                // if we stash a child here, `set_window_position` drags the
                // child within its parent (the main-window title-bar drag looks
                // dead) and the redock Z-order walk in `resolve_window_at_cursor`
                // — which matches real top-level frames against this map — never
                // finds the main frame (no redock ghost / no drop target).
                // Walk to GA_ROOT once at capture so the "cache holds the outer
                // frame" invariant matches what floater-create pre-registers.
                let raw = hwnd.0 as isize;
                #[cfg(target_os = "windows")]
                let raw = unsafe {
                    use windows_sys::Win32::UI::WindowsAndMessaging::{GetAncestor, GA_ROOT};
                    let root = GetAncestor(hwnd.0 as *mut std::ffi::c_void, GA_ROOT);
                    if root.is_null() { raw } else { root as isize }
                };
                state.bind_window_hwnd_if_absent(label, raw);
                tracing::debug!("[opacity] captured hwnd fast-path label={} hwnd={:#x} (outer via GA_ROOT)", label, raw);
                return;
            }
        }
    }
    // Fallback: pick the first eligible visible HWND not already mapped.
    //
    // For on-screen labels (`main`, tear-off `window-*`, promoted pool
    // windows) we MUST skip windows still parked at the warm-pool's
    // off-screen position: those are unpromoted pool members that are
    // `IsWindowVisible` but invisible to the user. Grabbing one binds the
    // label to a hidden window, so drag/close act on the wrong window
    // (root cause of the "window won't drag" regression). When capturing a
    // pool label itself the window legitimately IS off-screen, so the skip
    // is disabled for `window-pool-*` labels.
    let capturing_pool_label = label.starts_with("window-pool-");
    // The window list is filtered here (a Win32 question about the window, not
    // the registry); which of those is still unbound is decided by the claim,
    // under the registry's lock, so a second label can't take the same one.
    let mut candidates = Vec::new();
    for hwnd_raw in find_all_own_windows() {
        if !capturing_pool_label && unsafe { is_offscreen_pool_window(hwnd_raw) } {
            tracing::debug!(
                "[opacity] capture_hwnd_for_label: skipping off-screen pool window {:#x} for label={}",
                hwnd_raw as isize, label
            );
            continue;
        }
        candidates.push(hwnd_raw as isize);
    }
    match state.claim_free_window_hwnd(label, candidates) {
        Some(raw) => tracing::debug!("[opacity] captured hwnd fallback label={} hwnd={:#x}", label, raw),
        None if state.window_hwnd(label).is_some() => {
            tracing::debug!("[opacity] capture_hwnd_for_label: label={} was bound meanwhile, preserving", label)
        }
        None => tracing::warn!("[opacity] capture_hwnd_for_label: no available HWND for label={}", label),
    }
}

/// Whether a close asked for by label is one the launcher hears of at once: every window, a floater included, but
/// not a browser pane, which it was never told of.
pub(crate) fn reports_close_at_once(label: &str) -> bool {
    !crate::browser_pane::label::is_pane_label(label)
}

/// Pure routing predicate for `close_window_by_label` (task #29 round 2)
/// and the OS-close (WM_CLOSE) routing subclass in `client/wndproc.rs`
/// (task #30). A `window-*` label whose browser is registered must close
/// through `CloseWindowTask` — the only path that runs the CEF-148 demote /
/// imperative-srv-cleanup sequence. Everything else (floaters, labels
/// whose browser never registered or already unregistered) keeps the
/// platform fallback. Extracted so the routing decision is directly
/// unit-testable without constructing CEF browser objects.
pub(crate) fn should_route_close_through_task(label: &str, has_registered_browser: bool) -> bool {
    label.starts_with("window-") && has_registered_browser
}

#[cfg(test)]
mod own_window_tests {
    use super::{own_window, TableWindow};

    const MAIN: isize = 0x200b6;
    const FLOATER: isize = 0x20266;

    fn in_table(hwnd: isize, is_floater: bool) -> Option<TableWindow> {
        Some(TableWindow { hwnd, is_floater })
    }

    /// Redock closes the floating window twice. The second close can come when it is gone, and it closed the main
    /// window, and with it the app.
    #[test]
    fn a_floating_window_that_is_gone_picks_no_window() {
        assert_eq!(own_window("floating-abc123", None, || None, || Some(MAIN)), None);
    }

    /// Its browser's root window can be the main one, so the browser is not asked.
    #[test]
    fn a_floating_window_is_never_found_through_its_browser() {
        assert_eq!(own_window("floating-abc123", None, || Some(MAIN), || Some(MAIN)), None);
    }

    /// Windows gives a closed window's handle to a new one.
    #[test]
    fn a_floating_label_whose_handle_is_another_window_now_picks_none() {
        assert_eq!(own_window("floating-abc123", in_table(MAIN, false), || None, || Some(MAIN)), None);
    }

    #[test]
    fn a_floating_window_that_is_open_is_its_own() {
        assert_eq!(own_window("floating-abc123", in_table(FLOATER, true), || Some(MAIN), || Some(MAIN)), Some(FLOATER));
        assert_eq!(own_window("floating-pool-abc123", in_table(FLOATER, true), || None, || None), Some(FLOATER));
    }

    /// A browser pane is no window: its browser's root is the window that shows it.
    #[test]
    fn a_browser_pane_picks_no_window() {
        assert_eq!(own_window("browser-pane-abc123", None, || Some(MAIN), || Some(MAIN)), None);
    }

    #[test]
    fn a_second_window_is_its_own_or_none() {
        assert_eq!(own_window("window-abc123", in_table(0x30, false), || None, || Some(MAIN)), Some(0x30));
        assert_eq!(own_window("window-abc123", None, || Some(0x30), || Some(MAIN)), Some(0x30));
        assert_eq!(own_window("window-abc123", None, || None, || Some(MAIN)), None);
    }

    /// The main window keeps its own lookup: early on it can be in neither the table nor the registry.
    #[test]
    fn the_main_window_is_looked_up() {
        assert_eq!(own_window("main", in_table(MAIN, false), || None, || None), Some(MAIN));
        assert_eq!(own_window("main", None, || None, || Some(MAIN)), Some(MAIN));
        assert_eq!(own_window("main", None, || None, || None), None);
    }
}

#[cfg(test)]
mod close_routing_tests {
    use super::{reports_close_at_once, should_route_close_through_task};

    /// A floater closed by label must not stay listed until CEF has finished tearing its browser down.
    #[test]
    fn closing_a_floater_or_a_window_by_label_is_reported_at_once() {
        assert!(reports_close_at_once("floating-abc123"));
        assert!(reports_close_at_once("window-abc123"));
        assert!(!reports_close_at_once("browser-pane-abc123"), "a browser pane is not a window");
    }

    #[test]
    fn promoted_pool_window_with_browser_routes_through_task() {
        assert!(should_route_close_through_task("window-pool-abc123", true));
    }

    #[test]
    fn cold_path_window_with_browser_routes_through_task() {
        assert!(should_route_close_through_task("window-9f8e7d", true));
    }

    #[test]
    fn window_label_without_registered_browser_keeps_fallback() {
        // Browser gone or never registered — CloseWindowTask would no-op on
        // get_window_on_ui; the HWND fallback is the only close that can work.
        assert!(!should_route_close_through_task("window-pool-abc123", false));
    }

    #[test]
    fn floater_labels_keep_wm_close_path() {
        // Floaters close via their own outer-popup wndproc (#1957); routing
        // them through CloseWindowTask would mis-target (GA_ROOT → MAIN).
        assert!(!should_route_close_through_task("floating-abc123", true));
        assert!(!should_route_close_through_task("floating-pool-abc123", true));
    }

    #[test]
    fn main_and_foreign_labels_keep_fallback() {
        assert!(!should_route_close_through_task("main", true));
        assert!(!should_route_close_through_task("browser-pane-xyz", true));
    }
}
