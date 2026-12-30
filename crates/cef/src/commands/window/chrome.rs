// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// Window chrome handlers for the CEF host — minimize / maximize toggle.
//
// Third carve of the `commands::window` modularization (Plan 1). Both
// handlers are `pub` and dispatched by ipc.rs (re-exported
// `pub use chrome::*`). Pure move — no behavior change.

use std::sync::Arc;

use crate::state::AppState;

// Canonical label→top-level-HWND resolver from the sibling `lifecycle`
// module. We resolve by LABEL (not `find_own_top_level_window`, which returns
// the process's first visible top-level = the floater when one exists, so
// minimize/maximize would act on the wrong window). See P1 in
// docs/architecture/ARCHITECTURE_FLOATING_PANE_DOCKING_2026_05_30.md.
#[cfg(target_os = "windows")]
use super::lifecycle::{resolve_own_window_hwnd, resolve_window_hwnd_strict};

/// Minimize the window. Args: optional `{ "label": string }`; defaults to "main".
pub fn minimize_window(state: &Arc<AppState>, args: &serde_json::Value) -> Result<serde_json::Value, String> {
    let label = args.get("label").and_then(|v| v.as_str()).unwrap_or("main");
    #[cfg(target_os = "windows")]
    unsafe {
        use windows_sys::Win32::UI::WindowsAndMessaging::*;
        if let Some(hwnd) = resolve_own_window_hwnd(state, label) {
            ShowWindow(hwnd, SW_MINIMIZE);
        }
    }
    #[cfg(not(target_os = "windows"))]
    crate::ui_tasks::post_minimize_window(state, label);
    let _ = (state, args, label);
    Ok(serde_json::Value::Null)
}

/// Hide a floating window now, ahead of its close: the person has closed its last pane, and the window is gone on the next
/// frame while its layout save, view teardown and srv calls follow. Args: `{ "label": string }`; only `floating-*` labels, so a
/// stray call never hides the main window. The close that follows destroys it. `"show": true` shows it again: that close
/// did not happen, and a hidden window's pane would go on where nobody can see it.
pub fn hide_floater(state: &Arc<AppState>, args: &serde_json::Value) -> Result<serde_json::Value, String> {
    let label = args.get("label").and_then(|v| v.as_str()).unwrap_or_default();
    if !label.starts_with("floating-") {
        return Err("hide_floater takes the label of a floating window".to_string());
    }
    let show = args.get("show").and_then(|v| v.as_bool()).unwrap_or(false);
    #[cfg(target_os = "windows")]
    unsafe {
        use windows_sys::Win32::UI::WindowsAndMessaging::{ShowWindow, SW_HIDE, SW_SHOW};
        // The strict resolver: a label with no window of its own hides nothing (the other resolver falls back to
        // some top-level window of ours, which could be the main window).
        if let Some(hwnd) = resolve_window_hwnd_strict(state, label) {
            ShowWindow(hwnd, if show { SW_SHOW } else { SW_HIDE });
        }
    }
    #[cfg(not(target_os = "windows"))]
    crate::ui_tasks::post_window_shown(state, label, show);
    Ok(serde_json::Value::Null)
}

/// Maximize/unmaximize the window (toggle).
///
/// Args: `{ "label": string | null }` — optional window label. When omitted,
/// defaults to "main" (preserves single-window-build behavior). The frontend
/// reads its own label from the `?windowLabel=…` URL query and passes it
/// here so non-main windows act on the right CEF window.
pub fn maximize_window(state: &Arc<AppState>, args: &serde_json::Value) -> Result<serde_json::Value, String> {
    let label = args.get("label").and_then(|v| v.as_str()).unwrap_or("main");
    #[cfg(target_os = "windows")]
    unsafe {
        if let Some(hwnd) = resolve_own_window_hwnd(state, label) {
            toggle_maximize_hwnd(hwnd);
        }
    }
    #[cfg(not(target_os = "windows"))]
    crate::ui_tasks::post_maximize_window(state, label);
    let _ = (state, args, label);
    Ok(serde_json::Value::Null)
}

/// Toggle maximize/restore on an already-resolved HWND.
///
/// Split out of [`maximize_window`] so callers that ALREADY hold the raw
/// HWND on the UI thread can reuse the exact placement logic without
/// round-tripping through label resolution and JSON args — specifically the
/// drag-to-top snap in `ui_tasks::drag`'s move loop
/// (`SPEC_WINDOW_SNAP_MAXIMIZE_2026_09_04.md` §2.3), which runs inside a
/// modal message loop where re-resolving a label would be both pointless
/// and (given `resolve_own_window_hwnd` takes `&AppState` locks) needless
/// contention.
///
/// Caller must be on the thread owning the window (Win32 `ShowWindow`
/// rules); both current call sites are.
#[cfg(target_os = "windows")]
pub(crate) unsafe fn toggle_maximize_hwnd(hwnd: *mut std::ffi::c_void) {
    use windows_sys::Win32::UI::WindowsAndMessaging::*;
    let mut placement: WINDOWPLACEMENT = std::mem::zeroed();
    placement.length = std::mem::size_of::<WINDOWPLACEMENT>() as u32;
    GetWindowPlacement(hwnd, &mut placement);
    if placement.showCmd == SW_MAXIMIZE as u32 {
        ShowWindow(hwnd, SW_RESTORE);
    } else {
        ShowWindow(hwnd, SW_MAXIMIZE);
    }
}

/// Maximize an already-resolved HWND, with no toggle — a window that is
/// already maximized stays maximized.
///
/// The drag-to-top gesture needs this rather than [`toggle_maximize_hwnd`].
/// The gesture means "maximize", unconditionally: a toggle would be a
/// latent trap, silently restoring-down instead on any path where the
/// window is still maximized at release. That path is not currently
/// reachable — `ui_tasks::drag::begin_unmaximize_for_drag` restores a
/// maximized window at drag START, so by release it is never maximized —
/// but the gesture's meaning does not depend on that invariant holding, and
/// this function is what keeps the two independent.
#[cfg(target_os = "windows")]
pub(crate) unsafe fn maximize_hwnd(hwnd: *mut std::ffi::c_void) {
    use windows_sys::Win32::UI::WindowsAndMessaging::{ShowWindow, SW_MAXIMIZE};
    ShowWindow(hwnd, SW_MAXIMIZE);
}

/// Toggle a FLOATING pane's OS-window maximize via the pane-state reducer.
///
/// Args: `{ "label": "floating-<uuid>" }` — the floater's window label (the
/// frontend reads it from its `?windowLabel=` URL param). This is the
/// floating half of the shared maximize button (SPEC_PANE_STATE_REDUCER
/// §3.3a / REVISION 2026-05-29); docked magnify is routed frontend-side to
/// the backend and never reaches here.
///
/// Flow mirrors `set_window_opacity` (transparency.rs): dispatch the reducer
/// command, then apply the Win32 side-effect from the emitted event — never
/// inside the reducer (snapshot-and-drop, no I/O in the pure reducer). The
/// reducer owns the Normal↔Maximized state (and the restore rect); we
/// resolve the floater's outer HWND from `window_hwnds[label]` and, via
/// `SetWindowPos`, size it to the monitor work area on maximize or back to
/// the reducer-supplied normal rect on restore. We do NOT use
/// `ShowWindow(SW_MAXIMIZE)` — borderless `WS_POPUP` floaters have no usable
/// native maximize placement (it parks them top-left at current size).
///
/// Returns `{ "placement": "maximized" | "normal" }` for callers that want
/// the settled placement. The floating button itself is intentionally a
/// FIXED "Maximize" button (no icon flip), so it ignores the result — the
/// reducer is the single source of truth for placement.
///
/// Maximize is intentionally independent of edge-resize: it does NOT install
/// the HTTRANSPARENT WM_NCHITTEST child-subclass, so it cannot perturb the
/// redock hit-testing the way #1132's resize work did.
pub fn toggle_floating_maximize(
    state: &Arc<AppState>,
    args: &serde_json::Value,
) -> Result<serde_json::Value, String> {
    let label = args
        .get("label")
        .and_then(|v| v.as_str())
        .ok_or_else(|| "toggle_floating_maximize: label is required".to_string())?
        .to_string();
    // SPEC_PILLAR1_STEP2 Slice B Phase 4 — the frontend caller
    // (`FloatingMaximizeButton` in `blockframe.tsx`) already has
    // `nodeModel.blockId` in scope and passes it alongside `label`. Optional
    // for back-compat (older/mismatched builds): the srv write-through below
    // is silently skipped when absent, same as opacity's missing-
    // `backend_window_id` skip.
    let block_id = args.get("block_id").and_then(|v| v.as_str()).map(|s| s.to_string());

    // Read the floater's CURRENT (pre-toggle) screen rect so the reducer can
    // stash it as the restore target. Win32 physical pixels — the same space
    // `SetWindowPos` and `GetMonitorInfoW().rcWork` use, so no DPI conversion.
    #[cfg(target_os = "windows")]
    let current_rect = unsafe {
        use windows_sys::Win32::Foundation::RECT;
        use windows_sys::Win32::UI::WindowsAndMessaging::GetWindowRect;
        resolve_own_window_hwnd(state, &label).and_then(|hwnd| {
            let mut r: RECT = std::mem::zeroed();
            // Only stash a sane, non-degenerate rect. On GetWindowRect failure
            // or a zero/negative-area rect (e.g. a window mid-teardown), keep
            // `None` so the reducer records no restore target — a missing
            // restore rect makes the later restore a safe no-op rather than
            // sizing the floater to a 0×0 / inverted rect.
            if GetWindowRect(hwnd, &mut r) != 0 && r.right > r.left && r.bottom > r.top {
                Some(crate::state::PaneRect { left: r.left, top: r.top, right: r.right, bottom: r.bottom })
            } else {
                None
            }
        })
    };
    #[cfg(not(target_os = "windows"))]
    let current_rect: Option<crate::state::PaneRect> = None;
    // On macOS/Linux the floater is a CEF Views window. Delegate to the same
    // maximize/restore task used by normal windows — CEF Views handles the
    // toggle and restore geometry natively via window.maximize()/restore().
    // This must run before the reducer dispatch so the visual change is
    // immediate; the reducer still records the placement state for the UI.
    #[cfg(not(target_os = "windows"))]
    crate::ui_tasks::post_maximize_window(state, &label);

    // 1. Pure reducer dispatch — flips Normal↔Maximized, stashes/returns rect.
    let out = state.host_dispatch(crate::reducer::HostCommand::ToggleFloatingMaximize {
        label: label.clone(),
        current_rect,
    });

    // 2. Read the placement + restore rect the reducer settled on.
    let (placement, restore_rect) = out
        .events
        .iter()
        .find_map(|e| match e {
            crate::reducer::HostEvent::PaneWindowStateChanged { placement, restore_rect, .. } => {
                Some((*placement, *restore_rect))
            }
            _ => None,
        })
        .unwrap_or((crate::state::WindowPlacement::Normal, None));

    // 3. Apply the Win32 geometry AFTER dispatch (snapshot-and-drop, mirrors
    //    set_window_opacity). Borderless WS_POPUP floaters have no usable
    //    native maximize placement — `ShowWindow(SW_MAXIMIZE)` parks them at
    //    the top-left at current size — so we size to the monitor work area
    //    on maximize and back to the captured rect on restore.
    #[cfg(target_os = "windows")]
    {
        use crate::state::WindowPlacement;
        use windows_sys::Win32::Foundation::RECT;
        use windows_sys::Win32::Graphics::Gdi::{
            GetMonitorInfoW, MonitorFromWindow, MONITORINFO, MONITOR_DEFAULTTONEAREST,
        };
        use windows_sys::Win32::UI::WindowsAndMessaging::SetWindowPos;
        unsafe {
            // Floaters resolve via the `window_hwnds` cache (label → outer
            // HWND); the GA_ROOT walk would land on the owner.
            if let Some(hwnd) = resolve_own_window_hwnd(state, &label) {
                let target: Option<RECT> = match placement {
                    WindowPlacement::Maximized => {
                        // Work area (excludes taskbar) of the floater's monitor.
                        let hmon = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST);
                        if hmon.is_null() {
                            None
                        } else {
                            let mut mi: MONITORINFO = std::mem::zeroed();
                            mi.cbSize = std::mem::size_of::<MONITORINFO>() as u32;
                            if GetMonitorInfoW(hmon, &mut mi) != 0 {
                                Some(mi.rcWork)
                            } else {
                                None
                            }
                        }
                    }
                    // Normal/Minimized → restore to the captured rect (if any).
                    _ => restore_rect
                        .map(|r| RECT { left: r.left, top: r.top, right: r.right, bottom: r.bottom }),
                };
                if let Some(rc) = target {
                    SetWindowPos(
                        hwnd,
                        std::ptr::null_mut(),
                        rc.left,
                        rc.top,
                        rc.right - rc.left,
                        rc.bottom - rc.top,
                        // 0x0014 = SWP_NOZORDER (0x0004) | SWP_NOACTIVATE (0x0010).
                        0x0014,
                    );
                }
            }
        }
    }

    let placement_str = match placement {
        crate::state::WindowPlacement::Maximized => "maximized",
        _ => "normal",
    };
    // Tell the floater's page now, so its Maximize/Restore button flips without
    // waiting for the meta write-through below to round-trip through srv.
    crate::events::emit_event_to_top_level_windows(
        state,
        "floating_placement_changed",
        &serde_json::json!({ "label": &label, "placement": placement_str }),
    );

    // SPEC_PILLAR1_STEP2 Slice B Phase 4 — write-through to the block's
    // durable `meta` mirror (added in Phase 3 via the existing generic
    // `UpdateObjectMeta` RPC — no new srv code needed). Fire-and-forget on a
    // background thread, mirroring `set_window_opacity`'s write-through: a
    // slow/failed srv round-trip must never stall the maximize/restore the
    // user is actively triggering.
    //
    // Rect to persist: on Maximize (`current_rect`, the pre-toggle rect the
    // reducer just stashed as `last_known_normal_rect`) or on Restore
    // (`restore_rect`, the rect the reducer just handed back and the Win32
    // side-effect above just applied) — both describe "where the floater
    // sits/should sit when Normal", matching `pane:floating_normal_rect`'s
    // meaning. Omitted from the patch (not written as null) when unavailable
    // (e.g. `GetWindowRect` failed) — a partial merge leaves any
    // previously-persisted rect untouched rather than clearing it.
    if let Some(block_id) = block_id {
        let rect_to_persist = match placement {
            crate::state::WindowPlacement::Maximized => current_rect,
            _ => restore_rect,
        };
        let mut meta_patch = serde_json::json!({ "pane:floating_placement": placement_str });
        if let Some(r) = rect_to_persist {
            meta_patch["pane:floating_normal_rect"] = serde_json::json!({
                "left": r.left, "top": r.top, "right": r.right, "bottom": r.bottom,
            });
        }
        let web_endpoint = state.backend_endpoints.lock().web_endpoint.clone();
        let auth_key = state.auth_key.lock().clone();
        std::thread::spawn(move || {
            crate::client::backend_update_block_meta(&web_endpoint, &auth_key, &block_id, meta_patch);
        });
    }

    Ok(serde_json::json!({ "placement": placement_str }))
}

/// Whether a window is maximized. Args: `{ "label": string }`.
///
/// The page asks after its window resizes, so the Maximize/Restore button
/// follows changes it didn't make: a drag that restored a maximized floater,
/// the OS's own un-maximize (GNOME on a compositor move, Super+Down), macOS
/// zoom from the keyboard.
/// SPEC_FLOATING_PANE_WINDOW_CONTROLS_REFINEMENTS_2026_10_16 §4.2.
///
/// - Windows: a floater's maximize is the reducer's own geometry (borderless
///   `WS_POPUP`, no native placement), so the reducer answers for floaters;
///   any other window is asked with `IsZoomed`.
/// - macOS / Linux: CEF Views' `is_maximized()`, read on the UI thread.
///
/// Returns `{ "maximized": bool }`, or `{ "maximized": null }` when it can't
/// be told (the window isn't found, or on macOS/Linux the UI thread didn't
/// answer in time): callers then keep what they had rather than take a
/// guess for "not maximized".
pub fn is_window_maximized(state: &Arc<AppState>, args: &serde_json::Value) -> Result<serde_json::Value, String> {
    let label = args.get("label").and_then(|v| v.as_str()).unwrap_or("main");
    #[cfg(target_os = "windows")]
    let maximized = if label.starts_with("floating-") {
        let host = state.host_state.lock();
        Some(host.pane_window_states.get(label).is_some_and(|e| e.placement == crate::state::WindowPlacement::Maximized))
    } else {
        // SAFETY: resolving the HWND only reads the window table, and IsZoomed
        // only reads the window's state; a stale HWND returns 0.
        unsafe {
            resolve_own_window_hwnd(state, label)
                .map(|hwnd| windows_sys::Win32::UI::WindowsAndMessaging::IsZoomed(hwnd) != 0)
        }
    };
    #[cfg(not(target_os = "windows"))]
    let maximized = crate::ui_tasks::get_window_maximized_blocking(state, label);
    Ok(serde_json::json!({ "maximized": maximized }))
}

/// A tab- or window-level modal opened or closed in a window: tacked ("Always on top") floaters step down under that
/// window while one is open, so the person's modal is never under a floater. Args: `{ "label": "<window>", "open": bool }`.
/// Windows only (the tack is); a no-op elsewhere.
pub fn set_modal_open(args: &serde_json::Value) -> Result<serde_json::Value, String> {
    let label = args
        .get("label")
        .and_then(|v| v.as_str())
        .ok_or_else(|| "set_modal_open: label is required".to_string())?;
    let open = args
        .get("open")
        .and_then(|v| v.as_bool())
        .ok_or_else(|| "set_modal_open: open (bool) is required".to_string())?;
    #[cfg(target_os = "windows")]
    crate::floating_pane::set_window_modal_open(label, open);
    #[cfg(not(target_os = "windows"))]
    let _ = (label, open);
    Ok(serde_json::Value::Null)
}

/// Where the window's tabs are in its page, so that a first press on one of them reaches the page of a window that is not
/// in front (macOS, `ui_tasks/first_press.rs`). Args: `{ "label": "<window>", "width", "height", "tabs": [[left, top,
/// width, height]] }`, in CSS pixels. A no-op elsewhere: there the press reaches the page anyway.
pub fn set_tab_areas(state: &Arc<AppState>, args: &serde_json::Value) -> Result<serde_json::Value, String> {
    #[cfg(target_os = "macos")]
    {
        use crate::ui_tasks::first_press;
        let label = args.get("label").and_then(|v| v.as_str()).ok_or_else(|| "set_tab_areas: label is required".to_string())?;
        let areas = serde::Deserialize::deserialize(args).map_err(|e| format!("set_tab_areas: {e}"))?;
        first_press::answer_for_page_views(state);
        first_press::report(label, areas);
    }
    let _ = (state, args);
    Ok(serde_json::Value::Null)
}

/// "Always on top" for a floating pane — the header tack
/// (SPEC_FLOATING_PANE_ALWAYS_ON_TOP_2026_09_27 §5). Args:
/// `{ "label": "floating-…", "on": bool, "block_id"?: string }`.
///
/// 1. Pure reducer dispatch (`SetFloatingAlwaysOnTop`) records the flag.
/// 2. Windows: applies the z-order via `floating_pane::set_floater_always_on_top`
///    (topmost while this app is active; `floating_pane_wndproc` keeps it that
///    way on app switches).
/// 3. Writes `pane:floating_ontop` through to the block's meta in the
///    background (`true`, or removed when off) so the frontend can re-apply it
///    when the floater reloads.
///
/// Phase 1 is Windows-only; elsewhere the frontend doesn't show the tack
/// (`HostCaps.floatingAlwaysOnTop`), and this returns an error.
pub fn set_floating_always_on_top(
    state: &Arc<AppState>,
    args: &serde_json::Value,
) -> Result<serde_json::Value, String> {
    let label = args
        .get("label")
        .and_then(|v| v.as_str())
        .ok_or_else(|| "set_floating_always_on_top: label is required".to_string())?
        .to_string();
    let on = args
        .get("on")
        .and_then(|v| v.as_bool())
        .ok_or_else(|| "set_floating_always_on_top: on (bool) is required".to_string())?;
    let block_id = args.get("block_id").and_then(|v| v.as_str()).map(|s| s.to_string());

    #[cfg(not(target_os = "windows"))]
    {
        let _ = (state, block_id);
        return Err(format!(
            "set_floating_always_on_top: not supported on this platform yet (label={label}, on={on})"
        ));
    }

    #[cfg(target_os = "windows")]
    {
        state.host_dispatch(crate::reducer::HostCommand::SetFloatingAlwaysOnTop {
            label: label.clone(),
            on,
        });
        let applied = crate::floating_pane::set_floater_always_on_top(&label, on);
        if !applied {
            tracing::warn!(label = %label, on, "[ontop] set_floating_always_on_top: floater not found");
        }

        if let Some(block_id) = block_id {
            let meta_patch = serde_json::json!({
                "pane:floating_ontop": if on { serde_json::Value::Bool(true) } else { serde_json::Value::Null }
            });
            let web_endpoint = state.backend_endpoints.lock().web_endpoint.clone();
            let auth_key = state.auth_key.lock().clone();
            std::thread::spawn(move || {
                crate::client::backend_update_block_meta(&web_endpoint, &auth_key, &block_id, meta_patch);
            });
        }

        Ok(serde_json::json!({ "on": on, "applied": applied }))
    }
}
