// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// Window transparency / per-window opacity handlers for the CEF host.
//
// Fourth carve of the `commands::window` modularization (Plan 1). Pure
// move — no behavior change.
//
// `set_window_transparency`, `set_window_opacity`, `get_window_opacity`
// are `pub` and dispatched by ipc.rs (re-exported `pub use transparency::*`).
// `apply_window_opacity` / `remove_window_opacity` are private Win32 helpers
// used only by the two setters here. `find_all_own_windows` comes from the
// sibling `lifecycle` module (the fallback when a label's HWND hasn't been
// captured yet).
//
// In a process that started alpha-capable (app/mod.rs: the transparency setting, or a window was below 100% last
// time), on every platform: the page carries the opacity (ui_tasks::post_page_fade fades the app root with CSS) and no
// whole-window alpha is applied, so a menu painted opaque stays solid. A process that started opaque, which keeps
// sub-pixel text smoothing at 100%, and AGENTMUX_OPACITY_FADE=window use the platform mechanisms (uniform
// whole-window alpha, post-render, stock-CEF-safe):
//   Windows — WS_EX_LAYERED + SetLayeredWindowAttributes(LWA_ALPHA), inline
//             (Win32 window-style ops are safe from any thread).
//   macOS   — [NSWindow setAlphaValue:], via ui_tasks::post_set_window_alpha
//             (AppKit → must run on the UI thread).
//   Linux   — via ui_tasks::post_set_window_alpha (must run on the UI
//             thread). X11/XWayland: EWMH _NET_WM_WINDOW_OPACITY. Native
//             Wayland (the default on Wayland sessions) has no protocol, so
//             the task fades the page itself with CSS on the alpha-capable
//             window.

use std::sync::Arc;

use crate::state::AppState;

#[cfg(target_os = "windows")]
use super::lifecycle::find_all_own_windows;

/// SPEC_PILLAR1_STEP2 Slice A Phase 2 (reagent P1 on #1985) — trailing-edge
/// debounce for the srv opacity write-through, keyed by window label.
///
/// The frontend's opacity slider calls `set_window_opacity` on every
/// `onInput` tick with no debounce of its own — a drag can fire dozens of
/// calls/sec. Unsequenced writes would race: srv's `SetWindowOpacity` RPC
/// does an unconditional `store.update`, so out-of-order delivery could
/// persist a stale mid-drag value instead of the final one. The shared
/// `TrailingWriter` keeps only the latest value per label and writes it
/// once `OPACITY_WRITE_DEBOUNCE_MS` passes with no newer call, from one
/// worker thread — a burst collapses to exactly one write of the settled
/// value, while slowly spaced changes each still get their own write.
const OPACITY_WRITE_DEBOUNCE_MS: u64 = 400;

static OPACITY_WRITER: super::trailing_writer::TrailingWriter =
    super::trailing_writer::TrailingWriter::new("opacity", std::time::Duration::from_millis(OPACITY_WRITE_DEBOUNCE_MS));

/// Set window transparency/blur effects for a single window.
///
/// Targets exactly the window identified by `label` (from the frontend's URL
/// `windowLabel` param). Uses the `window_hwnds` map populated by
/// `capture_hwnd_for_label`. Falls back to `find_all_own_windows()` only
/// if the label's HWND hasn't been captured yet (e.g. very early startup).
pub fn set_window_transparency(state: &Arc<AppState>, args: &serde_json::Value) -> Result<serde_json::Value, String> {
    let transparent = args.get("transparent").and_then(|v| v.as_bool()).unwrap_or(false);
    let opacity = args.get("opacity").and_then(|v| v.as_f64()).unwrap_or(0.8);
    let label = args.get("label").and_then(|v| v.as_str()).unwrap_or("main").to_string();
    tracing::info!("set_window_transparency: label={} transparent={} opacity={}", label, transparent, opacity);

    // #48092: the page carries the opacity; no whole-window alpha is applied (see `set_window_opacity`).
    if crate::app::window_settings::page_carries_fade() {
        crate::ui_tasks::post_page_fade(state, &label, if transparent { opacity.clamp(0.0, 1.0) } else { 1.0 });
        return Ok(serde_json::Value::Null);
    }

    #[cfg(target_os = "windows")]
    {
        let hwnd_raw = state.window_hwnd(&label);
        let hwnds: Vec<*mut std::ffi::c_void> = if let Some(raw) = hwnd_raw {
            vec![raw as *mut std::ffi::c_void]
        } else {
            // HWND not yet captured (early startup). Fall back to process
            // enumeration as a best-effort. This path is temporary — once
            // set_window_init_status fires, future calls use the map.
            tracing::warn!("set_window_transparency: no hwnd for label={}, falling back to find_all_own_windows", label);
            find_all_own_windows()
        };
        for hwnd in hwnds {
            unsafe {
                if transparent {
                    apply_window_opacity(hwnd, opacity);
                } else {
                    remove_window_opacity(hwnd);
                }
            }
            tracing::info!("set_window_transparency: applied to {:?}", hwnd);
        }
    }

    // macOS — Track 1 of SPEC_TRANSPARENCY_MACOS_LINUX_2026_07_01: the
    // WindowServer analogue of the Win32 layered-window alpha above.
    // [NSWindow setAlphaValue:] fades the entire finished window (content,
    // chrome, and shadow) over the desktop — uniform whole-window alpha,
    // exactly the effect Windows ships. Needs no CEF/renderer cooperation.
    // Per-pixel ("glass") transparency is the separate patched-libcef track.
    #[cfg(target_os = "macos")]
    {
        let alpha = if transparent { opacity.clamp(0.0, 1.0) } else { 1.0 };
        crate::ui_tasks::post_set_window_alpha(state, &label, alpha);
    }

    // Linux — Track 1 (SPEC_TRANSPARENCY_MACOS_LINUX_2026_07_01): EWMH
    // _NET_WM_WINDOW_OPACITY, the X11/XWayland analogue of the Win32 layered
    // window and NSWindow.alphaValue arms above. Native Wayland has no
    // uniform-alpha protocol; the UI task fades the page with CSS there.
    #[cfg(target_os = "linux")]
    {
        let alpha = if transparent { opacity.clamp(0.0, 1.0) } else { 1.0 };
        crate::ui_tasks::post_set_window_alpha(state, &label, alpha);
    }

    let _ = state;

    Ok(serde_json::Value::Null)
}


/// Apply window-level opacity via WS_EX_LAYERED + SetLayeredWindowAttributes.
/// This makes the entire window semi-transparent (content + chrome).
#[cfg(target_os = "windows")]
unsafe fn apply_window_opacity(hwnd: *mut std::ffi::c_void, opacity: f64) {
    use windows_sys::Win32::UI::WindowsAndMessaging::*;

    let alpha = (opacity.clamp(0.0, 1.0) * 255.0) as u8;

    // Add WS_EX_LAYERED extended style
    let ex_style = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
    SetWindowLongPtrW(hwnd, GWL_EXSTYLE, ex_style | WS_EX_LAYERED as isize);

    // LWA_ALPHA = 0x02
    let result = SetLayeredWindowAttributes(hwnd, 0, alpha, 0x02);
    if result != 0 {
        tracing::info!("Applied window opacity: {} (alpha={})", opacity, alpha);
    } else {
        tracing::warn!("SetLayeredWindowAttributes failed");
    }
}

/// Remove window opacity — restore to fully opaque by removing WS_EX_LAYERED.
#[cfg(target_os = "windows")]
unsafe fn remove_window_opacity(hwnd: *mut std::ffi::c_void) {
    use windows_sys::Win32::UI::WindowsAndMessaging::*;
    let ex_style = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
    if (ex_style & WS_EX_LAYERED as isize) != 0 {
        SetWindowLongPtrW(hwnd, GWL_EXSTYLE, ex_style & !(WS_EX_LAYERED as isize));
        tracing::info!("Removed window opacity (WS_EX_LAYERED cleared)");
    }
}

/// Layer the window (or clear it) the way the OS fades a whole window: `Some` fades it to that opacity, `None`
/// restores it fully opaque.
#[cfg(target_os = "windows")]
unsafe fn apply_native_opacity(hwnd: *mut std::ffi::c_void, opacity: Option<f32>) {
    match opacity {
        Some(opacity) => apply_window_opacity(hwnd, opacity as f64),
        None => remove_window_opacity(hwnd),
    }
}

/// Whether the OS fades window `label` with a whole-window alpha. Every window, while the page does not carry the
/// fade; on Windows a floater always: it is a Win32 popup of our own under a windowed browser with an opaque base, not an
/// alpha-capable window, so a page fade only dims it toward that base and the desktop never shows through (the drop
/// guides' see-through floater, and its Browser pane).
fn os_fades(label: &str, page_fade: bool) -> bool {
    os_fades_on(label, page_fade, cfg!(target_os = "windows"))
}

fn os_fades_on(label: &str, page_fade: bool, windows: bool) -> bool {
    !page_fade || (windows && label.starts_with("floating-"))
}

/// The changes the OS applies as a whole-window alpha. None while the page carries the fade, except a Windows floater:
/// a window the OS fades fades its menus with it, so the page must be the only thing that fades (#48092).
fn native_changes(changes: &[(String, Option<f32>)], page_fade: bool) -> Vec<&(String, Option<f32>)> {
    changes.iter().filter(|(label, _)| os_fades(label, page_fade)).collect()
}

/// The `(label, opacity)` of each opacity event: `Some` for
/// `WindowOpacityApplied`, `None` for `WindowOpacityCleared` (fully opaque).
fn opacity_changes(events: &[crate::reducer::HostEvent]) -> Vec<(String, Option<f32>)> {
    events
        .iter()
        .filter_map(|ev| match ev {
            crate::reducer::HostEvent::WindowOpacityApplied { label, opacity, .. } => {
                Some((label.clone(), Some(*opacity)))
            }
            crate::reducer::HostEvent::WindowOpacityCleared { label, .. } => Some((label.clone(), None)),
            _ => None,
        })
        .collect()
}

/// Set opacity on exactly one window by label.
///
/// Routes through the host reducer (`HostCommand::SetWindowOpacity`) so the
/// change is auditable. The reducer emits `WindowOpacityApplied`; `host_dispatch`
/// reads the event and calls the Win32 helper directly (Win32 window-style ops
/// are safe from any thread). Replaces the global `set_window_transparency` path
/// for per-window calls.
pub fn set_window_opacity(
    state: &Arc<AppState>,
    args: &serde_json::Value,
) -> Result<serde_json::Value, String> {
    let label = args
        .get("label")
        .and_then(|v| v.as_str())
        .ok_or("set_window_opacity: missing label")?
        .to_string();
    let opacity = args
        .get("opacity")
        .and_then(|v| v.as_f64())
        .unwrap_or(1.0)
        .clamp(0.0, 1.0);

    let out = state.host_dispatch(crate::reducer::HostCommand::SetWindowOpacity {
        label: label.clone(),
        opacity: opacity as f32,
    });

    // Apply Win32 side-effect synchronously based on emitted event.
    // Reagent P1 on #868: the reducer emits `WindowOpacityApplied` for
    // opacity < 1.0 (clamped translucent value) and `WindowOpacityCleared`
    // for opacity >= 1.0. Matching only `WindowOpacityApplied` left
    // windows semi-transparent after the user restored full opacity.
    // Match both arms.
    let changes = opacity_changes(&out.events);

    // #48092: in a process that started alpha-capable (the default once a window has been below 100%; not with
    // `AGENTMUX_OPACITY_FADE=window`) the page carries the opacity and no whole-window alpha is applied, so a menu the
    // page paints opaque stays opaque over the desktop. A process that started opaque, to keep sub-pixel text
    // smoothing at 100%, fades the window with the OS for that session; the next start is alpha-capable.
    if crate::app::window_settings::page_fade_requested() {
        crate::app::window_settings::sync_opacity_marker(!state.host_state.lock().window_opacities.is_empty());
    }
    let page_fade = crate::app::window_settings::page_carries_fade();
    if page_fade {
        // What the OS fades (a Windows floater) is not faded by the page too: the two would multiply.
        for (ev_label, ev_opacity) in changes.iter().filter(|(label, _)| !os_fades(label, page_fade)) {
            crate::ui_tasks::post_page_fade(state, ev_label, ev_opacity.map_or(1.0, |o| o as f64));
        }
    }

    #[cfg(target_os = "windows")]
    for (ev_label, ev_opacity) in native_changes(&changes, page_fade) {
        match (state.window_hwnd(ev_label), ev_opacity) {
            (Some(raw), opacity) => unsafe { apply_native_opacity(raw as *mut std::ffi::c_void, *opacity) },
            (None, Some(_)) => {
                tracing::warn!("[opacity] set_window_opacity: no hwnd for label={}", ev_label);
            }
            (None, None) => {
                tracing::warn!("[opacity] set_window_opacity: no hwnd for label={} (clear)", ev_label);
            }
        }
    }

    // macOS and Linux where the OS fades the window (`native_changes` is empty where the page fade above carries the
    // opacity): SetWindowAlphaTask applies it on the UI thread — NSWindow.alphaValue on macOS;
    // _NET_WM_WINDOW_OPACITY on X11, a CSS page fade on native Wayland.
    #[cfg(any(target_os = "macos", target_os = "linux"))]
    for (ev_label, ev_opacity) in native_changes(&changes, page_fade) {
        crate::ui_tasks::post_set_window_alpha(state, ev_label, ev_opacity.map_or(1.0, |o| o as f64));
    }

    // SPEC_PILLAR1_STEP2 Slice A Phase 2 — write-through to srv's durable
    // `Window.opacity` mirror (added in Phase 1, #1982) so a crashed/
    // restarted host can restore it instead of defaulting to fully opaque
    // (`get_window_opacity` below reads it back). Platform-agnostic, so this
    // fires once per call, not once per platform.
    //
    // Debounced per label (see `OPACITY_WRITER` above,
    // reagent P1 on #1985) so a rapid burst — e.g. a slider drag, which
    // the frontend fires on every `onInput` tick with no debounce of its
    // own — collapses to exactly one outbound write of the final settled
    // value, instead of one thread + TCP connection per tick racing to
    // persist whichever happens to land last over the network. Silently
    // skipped when the label has no registered `backend_window_id` (e.g.
    // a pre-promote pool window, or a floating pane — see
    // SPEC_PILLAR1_STEP2_WINDOW_TOPOLOGY_PERSISTENCE_2026_07_06.md §1.B,
    // floating panes have no srv `Window` row to write to at all).
    for (ev_label, ev_opacity) in changes {
        let Some(window_id) = state.backend_window_id(&ev_label) else {
            tracing::debug!(
                label = %ev_label,
                "[opacity] set_window_opacity: no backend_window_id — skipping srv write-through"
            );
            continue;
        };
        let web_endpoint = state.backend_endpoints.lock().web_endpoint.clone();
        let auth_key = state.auth_key.lock().clone();
        OPACITY_WRITER.schedule(ev_label, move || {
            crate::client::backend_set_window_opacity(&web_endpoint, &auth_key, &window_id, ev_opacity);
        });
    }

    let _ = out;
    Ok(serde_json::Value::Null)
}

/// Return the currently tracked opacity for a label.
///
/// Reads from `HostState.window_opacities` — reflects the last value applied
/// via `set_window_opacity`, not the Win32 layer. Used by the frontend to
/// restore opacity on window init without an extra IPC round-trip.
///
/// SPEC_PILLAR1_STEP2 Slice A Phase 2 — a miss here means either "never set"
/// OR "fresh process after a crash/restart" (`window_opacities` starts
/// empty every launch). Falls back to srv's durable `Window.opacity` mirror
/// via `backend_get_window_opacity` in the latter case — the actual
/// reproject payoff of Phase 1's write-through. `async` (unlike the sibling
/// handlers in this file) so the blocking network read runs on tokio's
/// blocking-thread pool (`spawn_blocking`) rather than the async worker
/// thread handling this IPC request.
pub async fn get_window_opacity(
    state: &Arc<AppState>,
    args: &serde_json::Value,
) -> Result<serde_json::Value, String> {
    let label = args
        .get("label")
        .and_then(|v| v.as_str())
        .unwrap_or("main")
        .to_string();
    let host_memory = state.host_state.lock().window_opacities.get(&label).copied();
    if let Some(opacity) = host_memory {
        return Ok(serde_json::json!(opacity));
    }

    let opacity = match state.backend_window_id(&label) {
        Some(window_id) => {
            let web_endpoint = state.backend_endpoints.lock().web_endpoint.clone();
            let auth_key = state.auth_key.lock().clone();
            tokio::task::spawn_blocking(move || {
                crate::client::backend_get_window_opacity(&web_endpoint, &auth_key, &window_id)
            })
            .await
            .ok()
            .flatten()
            .unwrap_or(1.0)
        }
        None => 1.0,
    };
    Ok(serde_json::json!(opacity))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn changes() -> Vec<(String, Option<f32>)> {
        vec![("main".to_string(), Some(0.35)), ("win2".to_string(), None)]
    }

    #[test]
    fn the_os_fades_the_window_unless_the_page_carries_the_fade() {
        let all = changes();
        assert_eq!(native_changes(&all, false), all.iter().collect::<Vec<_>>());
        assert!(native_changes(&all, true).is_empty(), "no whole-window alpha while the page carries the fade");
    }

    /// A floater turned see-through for a drop (and given back after) is faded by the OS on Windows, whichever way the
    /// page fades the other windows; a window that is not a floater never is while the page carries the fade.
    #[test]
    fn a_windows_floater_is_faded_by_the_os_while_the_page_carries_every_other_fade() {
        for label in ["floating-abc", "floating-pool-abc"] {
            assert!(os_fades_on(label, true, true), "{label}: the OS fades a floater on Windows");
            assert!(!os_fades_on(label, true, false), "{label}: elsewhere the page carries it");
            assert!(os_fades_on(label, false, false), "{label}: the OS fades every window when the page does not");
        }
        for label in ["main", "window-pool-abc", "browser-pane-xyz"] {
            assert!(!os_fades_on(label, true, true), "{label}: the page fades it");
        }
    }

    /// A real window, as the host creates one: while the page carries the fade it is never layered, at any
    /// opacity from 35% to 100%, so a menu the page paints opaque is opaque over the desktop. Without the
    /// page fade the same change layers it (the control: the test can fail).
    #[cfg(target_os = "windows")]
    #[test]
    fn a_real_window_is_not_layered_while_the_page_carries_the_fade() {
        use windows_sys::Win32::UI::WindowsAndMessaging::*;

        let class: Vec<u16> = "STATIC\0".encode_utf16().collect();
        let hwnd = unsafe {
            CreateWindowExW(
                0,
                class.as_ptr(),
                class.as_ptr(),
                WS_POPUP,
                0,
                0,
                10,
                10,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null(),
            )
        };
        assert!(!hwnd.is_null(), "the test window is created");
        let layered = || unsafe { GetWindowLongPtrW(hwnd, GWL_EXSTYLE) & WS_EX_LAYERED as isize != 0 };

        let apply = |page_fade: bool, opacity: Option<f32>| {
            let change = vec![("main".to_string(), opacity)];
            for (_, o) in native_changes(&change, page_fade) {
                unsafe { apply_native_opacity(hwnd, *o) };
            }
        };

        assert!(!layered(), "a new window is not layered");
        for percent in [35, 50, 65, 80, 99] {
            apply(true, Some(percent as f32 / 100.0));
            assert!(!layered(), "the page carries a fade to {percent}%: the window is not layered");
        }
        apply(true, None);
        assert!(!layered(), "back to 100% with the page fade");

        apply(false, Some(0.35));
        assert!(layered(), "control: the OS fade layers the window");
        apply(false, None);
        assert!(!layered(), "control: 100% clears it");

        unsafe { DestroyWindow(hwnd) };
    }
}
