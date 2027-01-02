// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// Cross-window drag-and-drop commands for the CEF host.
// Ported from src-tauri/src/commands/drag.rs.
//
// These commands coordinate drag sessions that span multiple windows.
// The source window escalates a local pragmatic-dnd drag to a cross-window
// drag when the cursor leaves the window. Position updates are broadcast
// to all windows via CEF execute_javascript events.

use std::sync::Arc;

#[cfg(target_os = "windows")]
use cef::{ImplBrowser, ImplBrowserHost};

use crate::events;
use crate::state::{AppState, DragPayload, DragSession, DragType};

/// Sanity bounds for tear-off window dimensions. Frontend caps via
/// `window.outerWidth/Height` (CSS/DIP) but a malformed or hostile
/// arg should not be able to size the new window absurdly.
const TEAROFF_MIN_DIM: i32 = 200;
const TEAROFF_MAX_DIM: i32 = 8192;

/// Start a cross-window drag session.
pub fn start_cross_drag(state: &Arc<AppState>, args: &serde_json::Value) -> Result<serde_json::Value, String> {
    let drag_type: DragType = serde_json::from_value(
        args.get("dragType").cloned().unwrap_or_default()
    ).map_err(|e| format!("Invalid dragType: {}", e))?;
    let source_window = args.get("sourceWindow").and_then(|v| v.as_str()).unwrap_or("main").to_string();
    let source_workspace_id = args.get("sourceWorkspaceId").and_then(|v| v.as_str()).unwrap_or("").to_string();
    let source_tab_id = args.get("sourceTabId").and_then(|v| v.as_str()).unwrap_or("").to_string();
    let payload: DragPayload = serde_json::from_value(
        args.get("payload").cloned().unwrap_or_default()
    ).unwrap_or(DragPayload { block_id: None, tab_id: None, members: None });

    let drag_id = uuid::Uuid::new_v4().to_string();
    let now = agentmux_common::time::now_ms_u64();

    tracing::info!(drag_id = %drag_id, drag_type = ?drag_type, source_window = %source_window, "[dnd:cef] start_cross_drag");

    // Self-heal a STALE drag session before starting a new one. The reducer
    // enforces a singleton (StartDrag errors if one is already active), which
    // is correct for a genuinely-concurrent drag — but if a prior drag's
    // end/cancel never reached the host (the renderer threw mid-drop, or the
    // dragged pane/window was destroyed under it), `active_drag` would stay
    // Some forever and reject EVERY future tear-off ("drag session already
    // active"). No legitimate drag is held for tens of seconds, so an active
    // session older than STALE_MS is presumed dead: cancel it (EndDrag) so the
    // new drag can proceed. Belt-and-suspenders behind the frontend's
    // catch-path cancelCrossDrag — recovers even if the renderer never runs it.
    const STALE_MS: u64 = 30_000;
    if let Some(prev) = state.active_drag_snapshot() {
        if now.saturating_sub(prev.started_at) > STALE_MS {
            tracing::warn!(
                stale_drag_id = %prev.drag_id,
                age_ms = now.saturating_sub(prev.started_at),
                "[dnd:cef] clearing stale drag session before new start_cross_drag"
            );
            state.host_dispatch(crate::reducer::HostCommand::EndDrag {
                drag_id: prev.drag_id.clone(),
                outcome: crate::reducer::DragOutcome::Cancelled,
            });
        }
    }

    let session = DragSession {
        drag_id: drag_id.clone(),
        drag_type,
        source_window,
        source_workspace_id,
        source_tab_id,
        payload,
        started_at: now,
    };

    // PR #5 H.3 — sole drag-state mutation entry point. Reducer enforces
    // singleton invariant; if a drag is already active, the dispatch
    // emits a HostEvent::Error and leaves state unchanged. Mirroring the
    // pre-PR semantics, we still proceed with the renderer broadcast —
    // the legacy code unconditionally overwrote, but that masked a
    // genuine bug. Surface the singleton violation by checking the
    // returned event.
    let dispatch = state.host_dispatch(
        crate::reducer::HostCommand::StartDrag { session: session.clone() },
    );
    if dispatch.events.iter().any(|e| matches!(e, crate::reducer::HostEvent::Error { .. })) {
        return Err("a drag session is already active".to_string());
    }
    events::emit_event_all_windows(state, "cross-drag-start", &serde_json::to_value(&session).unwrap());

    Ok(serde_json::json!(drag_id))
}

/// Update cross-window drag with current cursor position.
pub fn update_cross_drag(state: &Arc<AppState>, args: &serde_json::Value) -> Result<serde_json::Value, String> {
    let drag_id = args.get("dragId").and_then(|v| v.as_str()).unwrap_or("").to_string();
    let screen_x = args.get("screenX").and_then(|v| v.as_f64()).unwrap_or(0.0);
    let screen_y = args.get("screenY").and_then(|v| v.as_f64()).unwrap_or(0.0);

    // PR #5 H.3 — read via reducer-aware helper.
    let session = state
        .get_drag_session(&drag_id)
        .ok_or_else(|| "no active drag session or drag_id mismatch".to_string())?;

    let target_window = hit_test_windows(state, screen_x, screen_y);

    events::emit_event_all_windows(state, "cross-drag-update", &serde_json::json!({
        "dragId": drag_id,
        "dragType": session.drag_type,
        "payload": session.payload,
        "targetWindow": target_window,
        "sourceWindow": session.source_window,
        "screenX": screen_x,
        "screenY": screen_y,
    }));

    Ok(serde_json::json!(target_window))
}

/// Complete a cross-window drag by committing the drop.
pub fn complete_cross_drag(state: &Arc<AppState>, args: &serde_json::Value) -> Result<serde_json::Value, String> {
    let drag_id = args.get("dragId").and_then(|v| v.as_str()).unwrap_or("").to_string();
    let target_window = args.get("targetWindow").and_then(|v| v.as_str()).map(|s| s.to_string());
    let screen_x = args.get("screenX").and_then(|v| v.as_f64()).unwrap_or(0.0);
    let screen_y = args.get("screenY").and_then(|v| v.as_f64()).unwrap_or(0.0);

    // PR #5 H.3 — atomic end-and-return via reducer. EndDrag returns
    // `ended_drag_session: Some(_)` iff the drag_id matched and the
    // session was actually consumed. None means: no session active OR
    // drag_id mismatch — both surface as Err here.
    let outcome = match &target_window {
        Some(t) => crate::reducer::DragOutcome::Dropped { target_label: t.clone() },
        None => crate::reducer::DragOutcome::TornOff { new_label: String::new() },
    };
    let dispatch = state.host_dispatch(
        crate::reducer::HostCommand::EndDrag { drag_id: drag_id.clone(), outcome },
    );
    let session = dispatch
        .ended_drag_session
        .ok_or_else(|| "no active drag session or drag_id mismatch".to_string())?;

    let result = if target_window.is_some() { "drop" } else { "tearoff" };
    tracing::info!(drag_id = %drag_id, result = %result, "[dnd:cef] complete_cross_drag");

    events::emit_event_all_windows(state, "cross-drag-end", &serde_json::json!({
        "dragId": drag_id,
        "result": result,
        "targetWindow": target_window,
        "screenX": screen_x,
        "screenY": screen_y,
        "payload": session.payload,
        "dragType": session.drag_type,
        "sourceWindow": session.source_window,
        "sourceWorkspaceId": session.source_workspace_id,
        "sourceTabId": session.source_tab_id,
    }));

    Ok(serde_json::Value::Null)
}

/// Cancel an active cross-window drag session.
pub fn cancel_cross_drag(state: &Arc<AppState>, args: &serde_json::Value) -> Result<serde_json::Value, String> {
    let drag_id = args.get("dragId").and_then(|v| v.as_str()).unwrap_or("").to_string();

    // PR #5 H.3 — atomic cancel via reducer. EndDrag's
    // `ended_drag_session.is_some()` distinguishes "actually ended"
    // from "no session / drag_id mismatch".
    let dispatch = state.host_dispatch(
        crate::reducer::HostCommand::EndDrag {
            drag_id: drag_id.clone(),
            outcome: crate::reducer::DragOutcome::Cancelled,
        },
    );
    if dispatch.ended_drag_session.is_none() {
        return Err("no active drag session or drag_id mismatch".to_string());
    }

    events::emit_event_all_windows(state, "cross-drag-end", &serde_json::json!({
        "dragId": drag_id,
        "result": "cancel",
    }));

    tracing::info!(drag_id = %drag_id, "[dnd:cef] cancel_cross_drag");
    Ok(serde_json::Value::Null)
}

/// Hit-test all open browser windows to find which one contains the cursor.
#[cfg(target_os = "windows")]
fn hit_test_windows(state: &Arc<AppState>, screen_x: f64, screen_y: f64) -> Option<String> {
    // The tab-drag hook's own lookup: comparing each browser's host handle
    // with the window rect never matched in CEF Views mode, where that
    // handle is null or a child window, so every cross-window drop of a
    // pane reported no target and tore off instead.
    let browsers: std::collections::HashMap<String, cef::Browser> = state.list_browsers().into_iter().collect();
    crate::commands::tear_off_hook::window_label_at(state, &browsers, screen_x.round() as i32, screen_y.round() as i32)
}

/// Linux/macOS: the window that last took a cross-window drop, from its own
/// DOM `drop` (`claim_cross_drag_target`), and when. There's no window hit
/// test off Windows; native Wayland gives no client its windows' positions.
#[cfg(not(target_os = "windows"))]
static CLAIMED_DROP_TARGET: std::sync::Mutex<Option<(String, std::time::Instant)>> = std::sync::Mutex::new(None);

/// How long a claim stays good for the drag-end that asks for it.
#[cfg(not(target_os = "windows"))]
const CLAIM_FRESH: std::time::Duration = std::time::Duration::from_secs(2);

/// A window took a cross-window drop (frontend `foreign-drop.ts`): the next
/// `update_cross_drag` answers it as the target. A no-op on Windows, which
/// hit-tests windows directly.
pub fn claim_cross_drag_target(args: &serde_json::Value) -> Result<serde_json::Value, String> {
    let label = args
        .get("windowLabel")
        .and_then(|v| v.as_str())
        .ok_or_else(|| "missing windowLabel".to_string())?;
    #[cfg(not(target_os = "windows"))]
    {
        tracing::info!(target: "dnd:cross", window_label = %label, "[dnd:cef] cross-window drop claimed");
        *CLAIMED_DROP_TARGET.lock().unwrap_or_else(|e| e.into_inner()) =
            Some((label.to_string(), std::time::Instant::now()));
    }
    #[cfg(target_os = "windows")]
    let _ = label;
    Ok(serde_json::Value::Null)
}

/// Off Windows: the window that claimed the drop, once, if the claim is fresh.
#[cfg(not(target_os = "windows"))]
fn hit_test_windows(_state: &Arc<AppState>, _screen_x: f64, _screen_y: f64) -> Option<String> {
    let claim = CLAIMED_DROP_TARGET.lock().unwrap_or_else(|e| e.into_inner()).take();
    claim.filter(|(_, at)| at.elapsed() < CLAIM_FRESH).map(|(label, _)| label)
}

/// Get the current cursor position on screen.
pub fn get_cursor_point() -> Result<serde_json::Value, String> {
    #[cfg(target_os = "windows")]
    {
        use windows_sys::Win32::Foundation::POINT;
        use windows_sys::Win32::UI::WindowsAndMessaging::GetCursorPos;
        unsafe {
            let mut pt: POINT = std::mem::zeroed();
            GetCursorPos(&mut pt);
            return Ok(serde_json::json!({ "x": pt.x, "y": pt.y }));
        }
    }
    #[allow(unreachable_code)]
    Ok(serde_json::json!({ "x": 0, "y": 0 }))
}

/// Check whether the primary mouse button is currently pressed.
pub fn get_mouse_button_state() -> Result<serde_json::Value, String> {
    #[cfg(target_os = "windows")]
    {
        use windows_sys::Win32::UI::Input::KeyboardAndMouse::GetAsyncKeyState;
        let state = unsafe { GetAsyncKeyState(0x01) }; // VK_LBUTTON
        return Ok(serde_json::json!((state as u16 & 0x8000) != 0));
    }
    #[cfg(target_os = "macos")]
    {
        // No permission needed, unlike an event tap.
        #[link(name = "CoreGraphics", kind = "framework")]
        extern "C" {
            fn CGEventSourceButtonState(state_id: i32, button: u32) -> bool;
        }
        const COMBINED_SESSION_STATE: i32 = 0; // kCGEventSourceStateCombinedSessionState
        const LEFT_BUTTON: u32 = 0; // kCGMouseButtonLeft
        let down = unsafe { CGEventSourceButtonState(COMBINED_SESSION_STATE, LEFT_BUTTON) };
        return Ok(serde_json::json!(down));
    }
    #[cfg(target_os = "linux")]
    {
        // Native Wayland gives no client the pointer's buttons, and XWayland's
        // view of them is wrong for a Wayland window (up while it is held), so
        // say it can't be read: the page then decides from the Escape key.
        if crate::app::SELECTED_OZONE_PLATFORM.get().map(String::as_str) == Some("wayland") {
            return Err("native Wayland: the pointer's buttons can't be read".to_string());
        }
        // X11 (the app on X or XWayland): the pointer's button mask on the
        // root window.
        use x11rb::connection::Connection;
        use x11rb::protocol::xproto::{ConnectionExt as _, KeyButMask};
        let (conn, screen) = x11rb::connect(None).map_err(|e| format!("X11 connect: {e}"))?;
        let root = conn.setup().roots[screen].root;
        let reply = conn
            .query_pointer(root)
            .map_err(|e| format!("X11 query_pointer: {e}"))?
            .reply()
            .map_err(|e| format!("X11 query_pointer reply: {e}"))?;
        return Ok(serde_json::json!(reply.mask.contains(KeyButMask::BUTTON1)));
    }
    #[allow(unreachable_code)]
    Ok(serde_json::json!(false))
}

/// Replace the system no-drop cursor with a crosshair during drag.
pub fn set_drag_cursor() -> Result<serde_json::Value, String> {
    #[cfg(target_os = "windows")]
    {
        use windows_sys::Win32::UI::WindowsAndMessaging::{
            CopyIcon, LoadCursorW, SetSystemCursor, IDC_CROSS, OCR_NO,
        };
        unsafe {
            let cross = LoadCursorW(std::ptr::null_mut(), IDC_CROSS);
            if !cross.is_null() {
                let copy = CopyIcon(cross);
                if !copy.is_null() {
                    SetSystemCursor(copy, OCR_NO);
                }
            }
        }
    }
    Ok(serde_json::Value::Null)
}

/// Restore all system cursors to defaults.
pub fn restore_drag_cursor() -> Result<serde_json::Value, String> {
    #[cfg(target_os = "windows")]
    {
        use windows_sys::Win32::UI::WindowsAndMessaging::{SystemParametersInfoW, SPI_SETCURSORS};
        unsafe {
            SystemParametersInfoW(SPI_SETCURSORS, 0, std::ptr::null_mut(), 0);
        }
    }
    Ok(serde_json::Value::Null)
}

/// Release mouse capture after an HTML5 drag ends outside the window.
pub fn release_drag_capture(state: &Arc<AppState>) -> Result<serde_json::Value, String> {
    #[cfg(target_os = "windows")]
    {
        use windows_sys::Win32::UI::Input::KeyboardAndMouse::ReleaseCapture;
        use windows_sys::Win32::UI::WindowsAndMessaging::{
            EnumChildWindows, PostMessageW, WM_CANCELMODE,
        };
        use windows_sys::Win32::Foundation::{BOOL, LPARAM};

        // Use the main browser's HWND, or find_own_top_level_window as fallback.
        // Phase H.2.b — reducer-aware lookup with fallback.
        let hwnd = state
            .get_browser("main")
            .and_then(|b| b.host())
            .map(|h| h.window_handle().0 as *mut std::ffi::c_void)
            .unwrap_or_else(|| unsafe { super::window::find_own_top_level_window() });

        if !hwnd.is_null() {
            unsafe {
                ReleaseCapture();
                PostMessageW(hwnd, WM_CANCELMODE, 0, 0);
                unsafe extern "system" fn cancel_child(child: *mut std::ffi::c_void, _: LPARAM) -> BOOL {
                    PostMessageW(child, WM_CANCELMODE, 0, 0);
                    1
                }
                EnumChildWindows(hwnd, Some(cancel_child), 0);
            }
        }
    }
    let _ = state;
    Ok(serde_json::Value::Null)
}

/// Phase 6 — frontend signal that a pool window's renderer is
/// ready to receive `pool:promote`. Called from awaitPoolPromote
/// AFTER the listener is installed. Only after this signal does
/// the window enter the pool queue (otherwise emit_event_to_window
/// would race the listener install and lose promote events).
pub fn pool_window_ready(
    state: &Arc<AppState>,
    args: &serde_json::Value,
) -> Result<serde_json::Value, String> {
    let label = args
        .get("label")
        .and_then(|v| v.as_str())
        .ok_or_else(|| "missing label".to_string())?;
    // Its page loaded, so the app page loads again (before the refill it triggers).
    crate::client::page_unreachable::note_loaded(label);
    crate::client::boot_watchdog::note_booted(label);
    super::window_pool::mark_pool_window_renderer_ready(state, label);
    Ok(serde_json::Value::Null)
}

pub fn pane_pool_window_ready(
    state: &Arc<AppState>,
    args: &serde_json::Value,
) -> Result<serde_json::Value, String> {
    let label = args
        .get("label")
        .and_then(|v| v.as_str())
        .ok_or_else(|| "missing label".to_string())?;
    crate::client::boot_watchdog::note_booted(label);
    super::window_pool::mark_pane_pool_window_renderer_ready(state, label);
    Ok(serde_json::Value::Null)
}

/// Phase 6 — promote a pre-warmed pool window for tear-off.
/// Returns the promoted window's label, or an error string if the
/// pool was empty (caller should fall back to open_window_at_position).
/// Args: { workspaceId, screenX, screenY }.
pub fn tear_off_pool_promote(
    state: &Arc<AppState>,
    args: &serde_json::Value,
) -> Result<serde_json::Value, String> {
    let workspace_id = args
        .get("workspaceId")
        .and_then(|v| v.as_str())
        .ok_or_else(|| "missing workspaceId".to_string())?;
    let screen_x = args
        .get("screenX")
        .and_then(|v| v.as_f64())
        .ok_or_else(|| "missing screenX".to_string())? as i32;
    let screen_y = args
        .get("screenY")
        .and_then(|v| v.as_f64())
        .ok_or_else(|| "missing screenY".to_string())? as i32;
    // Optional source-window dimensions for size-matching tear-off.
    let width = args
        .get("width")
        .and_then(|v| v.as_f64())
        .map(|w| (w as i32).clamp(TEAROFF_MIN_DIM, TEAROFF_MAX_DIM));
    let height = args
        .get("height")
        .and_then(|v| v.as_f64())
        .map(|h| (h as i32).clamp(TEAROFF_MIN_DIM, TEAROFF_MAX_DIM));
    // Optional tab anchor — the screen point where the user grabbed
    // the tab. Backend positions the new window so its first tab lands
    // at that point so the cursor stays on the same visual element
    // across the handoff (Chrome-style no-teleport tear-off).
    let tab_anchor_x = args.get("tabAnchorX").and_then(|v| v.as_f64()).map(|n| n as i32);
    let tab_anchor_y = args.get("tabAnchorY").and_then(|v| v.as_f64()).map(|n| n as i32);
    // A picture that followed the cursor (live_follow.rs) says where the window opens: where the user saw it,
    // whole on the monitor the pointer is on.
    #[cfg(target_os = "windows")]
    let (screen_x, screen_y, tab_anchor_x, tab_anchor_y) = match super::live_follow::landing() {
        Some(landing) => {
            use super::window_pool::{POOL_HEIGHT, POOL_WIDTH};
            let size = (width.unwrap_or(POOL_WIDTH) as f64, height.unwrap_or(POOL_HEIGHT) as f64);
            let (x, y) = landing.open_at(size);
            (landing.pointer.0, landing.pointer.1, Some(x), Some(y))
        }
        None => (screen_x, screen_y, tab_anchor_x, tab_anchor_y),
    };

    match super::window_pool::promote_pool_window(
        state,
        workspace_id,
        screen_x,
        screen_y,
        width,
        height,
        tab_anchor_x,
        tab_anchor_y,
        None,
        None,
        false, // tab tear-off, not a tray panel
        args.get("snapshot").and_then(|v| v.as_str()),
    ) {
        Some(label) => Ok(serde_json::json!(label)),
        None => {
            // Pool exhausted on all platforms (Phase 7 implemented pool on macOS/Linux).
            // Frontend falls back to cold-path window creation.
            tracing::warn!(
                target: "dnd:tearoff:pool",
                workspace_id = %workspace_id,
                "[pool] pool exhausted on tear-off — frontend will cold-path"
            );
            Err("pool_exhausted".to_string())
        }
    }
}

/// Open a new window at a specific screen position (tear-off).
/// Creates a new CEF browser window positioned so the cursor lands in the title bar.
pub fn open_window_at_position(state: &Arc<AppState>, args: &serde_json::Value) -> Result<serde_json::Value, String> {
    open_window_placed(state, args, None)
}

/// [`open_window_at_position`], and on Windows the window is then put at `pixels` (`window::placement`).
pub(crate) fn open_window_placed(
    state: &Arc<AppState>,
    args: &serde_json::Value,
    pixels: Option<(i32, i32, i32, i32)>,
) -> Result<serde_json::Value, String> {
    // Refuse while a pane is mid-close (H.7) or the instance is quitting.
    state.check_top_level_creation_allowed("open_window_at_position")?;

    let screen_x = args.get("screenX").and_then(|v| v.as_f64()).unwrap_or(0.0);
    let screen_y = args.get("screenY").and_then(|v| v.as_f64()).unwrap_or(0.0);
    let workspace_id = args.get("workspaceId").and_then(|v| v.as_str()).unwrap_or("").to_string();

    let window_id = uuid::Uuid::new_v4();
    let label = format!("window-{}", window_id.simple());
    // Built while a login start holds "main" (a session restore bringing a window back): held with it.
    state.start_hidden.hold_also(&label);

    // Source-window-matching tear-off size. Frontend captures
    // window.outerWidth/Height of the dragged-from window and passes
    // them through; cold path falls back to the historical default if
    // the args are absent (manual host RPC, etc.).
    let win_w = args
        .get("width")
        .and_then(|v| v.as_f64())
        .map(|w| (w as i32).clamp(TEAROFF_MIN_DIM, TEAROFF_MAX_DIM))
        .unwrap_or(1200);
    let win_h = args
        .get("height")
        .and_then(|v| v.as_f64())
        .map(|h| (h as i32).clamp(TEAROFF_MIN_DIM, TEAROFF_MAX_DIM))
        .unwrap_or(800);

    // Optional tab anchor — see warm-pool path comment.
    let tab_anchor_x = args.get("tabAnchorX").and_then(|v| v.as_f64()).map(|n| n as i32);
    let tab_anchor_y = args.get("tabAnchorY").and_then(|v| v.as_f64()).map(|n| n as i32);

    // Anchor is the new window's outer top-left (frontend pre-computed,
    // chrome inset already subtracted). See window_pool.rs for full
    // rationale. Negative coords valid on multi-monitor.
    let (pos_x, pos_y) = match (tab_anchor_x, tab_anchor_y) {
        (Some(ax), Some(ay)) => (ax, ay),
        _ => (
            ((screen_x - win_w as f64 / 2.0).max(0.0)) as i32,
            ((screen_y - 16.0).max(0.0)) as i32,
        ),
    };

    tracing::info!(
        label = %label, pos_x = %pos_x, pos_y = %pos_y,
        workspace_id = %workspace_id,
        "[dnd:cef] open_window_at_position"
    );

    let url = tear_off_url(state, &label, &workspace_id);

    // Phase B.5 (window_meta step d) — push the pre-create
    // handoff (label + kind + parent). Tear-offs are FullInstance
    // with no parent. Replaces the previous parallel
    // `window_meta.insert` + `pending_window_labels.push` pair.
    //
    // Phase F.1 — routed through the host reducer.
    state.host_dispatch(
        crate::reducer::HostCommand::EnqueuePendingWindowCreation {
            entry: crate::state::PendingWindowCreation {
                label: label.clone(),
                kind: crate::state::WindowKind::FullInstance,
                parent_instance_id: None,
            },
        },
    );

    // Post to CEF UI thread — window_create_top_level must run there.
    // true = frameless: tear-off windows use the same custom title bar as main.
    // A restored window (`open_restored_window`) is not opened on a display that is gone.
    let keep = args.get("keepOnADisplay").and_then(|v| v.as_bool()).unwrap_or(false);
    #[cfg(target_os = "windows")]
    if let Some(pixels) = pixels {
        super::window::placement::place_when_created(&label, pixels);
    }
    #[cfg(not(target_os = "windows"))]
    let _ = pixels;
    crate::ui_tasks::post_create_window_with(state, &url, &label, (pos_x, pos_y, win_w, win_h), true, keep);

    // Phase B.7.3.3 — the launcher's typed events
    // (`Event::WindowOpened` + `Event::WindowInstanceAssigned` +
    // `Event::BackendWindowIdRegistered`) flow through the CEF JS
    // bridge to drive the InstancePanel atoms. No sync emit here.

    Ok(serde_json::json!(label))
}

/// The page of a torn-off window: the frontend with its IPC port, label and workspace, or the error page when the
/// frontend's files are missing.
fn tear_off_url(state: &Arc<AppState>, label: &str, workspace_id: &str) -> String {
    let ipc_port = *state.ipc_port.lock();
    match super::window::resolve_frontend_base_url(ipc_port) {
        Ok(base_url) => {
            let separator = if base_url.contains('?') { "&" } else { "?" };
            let mut u = format!(
                "{}{}ipc_port={}&windowLabel={}",
                base_url, separator, ipc_port, label
            );
            if !workspace_id.is_empty() {
                u.push_str(&format!("&workspaceId={}", workspace_id));
            }
            u
        }
        Err(e) => {
            tracing::error!(
                error = %e,
                label = %label,
                "[dnd:cef] frontend assets unavailable — opening static error page on tear-off",
            );
            super::window::assets_missing_data_url(&e)
        }
    }
}

/// Signal that a JS-level drag is starting or ending (Linux GTK guard).
pub fn set_js_drag_active(_args: &serde_json::Value) -> Result<serde_json::Value, String> {
    // No-op on Windows/macOS. Linux would need an atomic flag.
    Ok(serde_json::Value::Null)
}

/// Tear-off Phase 2 — the Win32 SC_MOVE handshake.
///
/// Called from `requestTearOff` in tabbar.tsx AFTER the frontend has
/// already (a) called WorkspaceService.TearOffTab to move the tab into
/// a new workspace, and (b) called open_window_at_position to spawn
/// the destination window. This handler waits for the destination
/// window's HWND to register, then issues the Win32 SC_MOVE so the
/// new window enters the OS modal move-loop and follows the cursor
/// at full opacity (no ghost) until mouseup.
///
/// Per spec §0 the cold-path version (no warm pool) accepts a
/// ~150-300 ms first-paint flash for Phase 2 verification only;
/// Phase 6 replaces that with a pre-warmed pool to hit the 0 ms
/// target. The ≤ 8 ms handshake budget from §0 applies from this
/// phase onward and is measured by `tear_off.handshake_ms` —
/// excluded from the budget is only the registration-wait, which
/// goes away with the warm pool.
///
/// See docs/specs/SPEC_TAB_TEAR_OFF_SIZE_PRESERVATION_2026_04_26.
pub fn tear_off_sc_move_handshake(
    state: &Arc<AppState>,
    args: &serde_json::Value,
) -> Result<serde_json::Value, String> {
    let t_start = std::time::Instant::now();

    let source_label = args
        .get("sourceWindowLabel")
        .and_then(|v| v.as_str())
        .ok_or_else(|| "missing sourceWindowLabel".to_string())?
        .to_string();
    let dest_label = args
        .get("destWindowLabel")
        .and_then(|v| v.as_str())
        .ok_or_else(|| "missing destWindowLabel".to_string())?
        .to_string();
    // Error on missing/malformed coords rather than defaulting to (0,0):
    // a silent default would put the new window at screen origin with no
    // diagnostic, looking like a feature bug when it's actually a wire
    // contract bug.
    let cursor_x = args
        .get("cursorX")
        .and_then(|v| v.as_f64())
        .ok_or_else(|| "missing or invalid cursorX".to_string())? as i32;
    let cursor_y = args
        .get("cursorY")
        .and_then(|v| v.as_f64())
        .ok_or_else(|| "missing or invalid cursorY".to_string())? as i32;

    // Phase 4 args — drive the WH_MOUSE_LL hook + finalize event.
    // Optional in case a future call site doesn't need merge detection;
    // if any are missing/empty, we skip the hook install and the
    // dragged window simply ends as a standalone after mouseup.
    #[cfg(target_os = "windows")]
    let tab_id = args
        .get("tabId")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();
    #[cfg(target_os = "windows")]
    let source_ws_id = args
        .get("sourceWsId")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();
    #[cfg(target_os = "windows")]
    let dest_ws_id = args
        .get("destWsId")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();
    // Phase 5 — original tab index for cancel-back (ESC or drop on
    // source strip). Defaults to 0 if missing — cancel-back will
    // reinsert at start, which is best-effort if the caller didn't
    // provide the real index.
    #[cfg(target_os = "windows")]
    let original_tab_index = args
        .get("originalTabIndex")
        .and_then(|v| v.as_u64())
        .unwrap_or(0) as usize;
    // Phase 5 — was the tab pinned in its source workspace?
    // Threaded into HookContext so the cancel-back payload can tell
    // the backend to restore into pinnedtabids vs tabids. Defaults
    // to false (regular tab). (gemini PR #567 round-6 MEDIUM)
    #[cfg(target_os = "windows")]
    let was_pinned = args
        .get("wasPinned")
        .and_then(|v| v.as_bool())
        .unwrap_or(false);

    // Win32-only path. The HWND poll, ReleaseCapture, and the SC_MOVE
    // post all live inside the cfg block — on macOS / Linux the
    // function returns Ok(null) immediately (Phase 7 adds platform
    // equivalents). Without this gate the 2s HWND-poll would run on
    // every platform with no benefit.
    #[cfg(target_os = "windows")]
    let handshake_ms: f64 = {
        // Wait for the destination browser's HWND to be available —
        // the window-create posts to the CEF UI thread asynchronously
        // and the browser is registered in state.browsers via
        // on_after_created. Poll with the mutex released between
        // checks. 2s deadline is generous; cold-path window creation
        // typically completes in 150-300 ms. Phase 6 (warm pool) drops
        // this to <16 ms.
        let dest_hwnd = wait_for_browser_hwnd(state, &dest_label, std::time::Duration::from_millis(2000))
            .ok_or_else(|| format!("dest window not registered within 2s: {}", dest_label))?;

        // Phase 4 — install the WH_MOUSE_LL hook on a dedicated thread
        // BEFORE PostMessageW(SC_MOVE) so the hook is armed when the
        // user starts moving. Otherwise the first cursor positions of
        // the move-loop would be missed. Skip if any merge-related
        // arg is empty (Phase 2 callers).
        if !tab_id.is_empty() && !source_ws_id.is_empty() && !dest_ws_id.is_empty() {
            crate::commands::tear_off_hook::start_tear_off_tracking(
                state.clone(),
                source_label.clone(),
                dest_label.clone(),
                tab_id.clone(),
                source_ws_id.clone(),
                dest_ws_id.clone(),
                original_tab_index,
                was_pinned,
            )?;
        }

        let t_handshake = std::time::Instant::now();

        unsafe {
            use windows_sys::Win32::UI::Input::KeyboardAndMouse::ReleaseCapture;
            use windows_sys::Win32::UI::WindowsAndMessaging::{
                PostMessageW, SetForegroundWindow, HTCAPTION, SC_MOVE, WM_SYSCOMMAND,
            };

            // Drop whatever capture this thread may hold (defensive —
            // ReleaseCapture only affects the calling thread's
            // capture, so this is a no-op for OLE-owned capture on
            // the source webview's thread; harmless either way).
            ReleaseCapture();

            // Bring the destination forward. Windows grabs capture
            // automatically when entering the SC_MOVE modal loop, so
            // we don't call SetCapture explicitly here — it would
            // fail anyway since `dest_hwnd` doesn't belong to this
            // thread (Win32 SetCapture requires same-thread ownership).
            // If empirically SC_MOVE turns out to need the capture
            // pre-set, we'll post a UI-thread task to do it; for now
            // the simpler path matches Chrome's observed behaviour.
            SetForegroundWindow(dest_hwnd);

            let lparam = ((cursor_y as i32 as u32) << 16) | (cursor_x as i32 as u32 & 0xFFFF);
            // PostMessageW returns BOOL — 0 means the post failed (e.g.
            // dest HWND went invalid between wait_for_browser_hwnd and
            // here, or the message queue rejected the post). Return an
            // error so the frontend doesn't silently treat tear-off as
            // complete; the UI can fall back / log.
            let post_ok = PostMessageW(
                dest_hwnd,
                WM_SYSCOMMAND,
                (SC_MOVE as usize) | (HTCAPTION as usize),
                lparam as isize,
            );
            if post_ok == 0 {
                let last_err = windows_sys::Win32::Foundation::GetLastError();
                return Err(format!(
                    "PostMessageW(SC_MOVE) failed: GetLastError={}",
                    last_err
                ));
            }
        }

        t_handshake.elapsed().as_micros() as f64 / 1000.0
    };

    #[cfg(not(target_os = "windows"))]
    let handshake_ms: f64 = {
        // macOS (host-side manual move loop) and Linux (BeginWindowDrag →
        // _NET_WM_MOVERESIZE / xdg_toplevel.move) have their own drag paths;
        // this handshake-timing value stays a no-op on non-Windows so the IPC
        // contract exists and the rest of the pipeline can be cross-platform.
        let _ = (state, &dest_label);
        0.0
    };

    let total_ms = t_start.elapsed().as_micros() as f64 / 1000.0;

    tracing::info!(
        target: "dnd:tearoff",
        source = %source_label,
        dest = %dest_label,
        cursor_x = %cursor_x,
        cursor_y = %cursor_y,
        handshake_ms = %handshake_ms,
        total_ms = %total_ms,
        "[dnd:tearoff] SC_MOVE handshake complete"
    );

    Ok(serde_json::json!({
        "handshakeMs": handshake_ms,
        "totalMs": total_ms,
    }))
}

/// Install the global mouse hook for an ordinary in-strip tab drag —
/// the cross-window tab remount gesture
/// (docs/specs/SPEC_CROSS_WINDOW_TAB_REMOUNT_2026_07_11 §4.1). Called by the
/// frontend at tab-drag start; the hook self-uninstalls on mouseup/ESC,
/// with stop_tab_drag_tracking as the dragend belt-and-suspenders.
/// No-op on non-Windows (the hook layer is win32-only until the
/// tear-off spec's Phase 7 trackers land).
pub fn start_tab_drag_tracking(
    state: &Arc<AppState>,
    args: &serde_json::Value,
) -> Result<serde_json::Value, String> {
    let source_label = args
        .get("sourceWindowLabel")
        .and_then(|v| v.as_str())
        .ok_or_else(|| "missing sourceWindowLabel".to_string())?
        .to_string();
    // A pane or pane-tab drag: its Escape is watched, and with `paneFollow` its picture is moved too.
    if args.get("escapeOnly").and_then(|v| v.as_bool()).unwrap_or(false) {
        if args.get("paneFollow").and_then(|v| v.as_bool()).unwrap_or(false) {
            crate::commands::tear_off_hook::start_pane_drag_tracking(state.clone(), source_label)?;
        } else {
            crate::commands::tear_off_hook::start_escape_watch(state.clone(), source_label)?;
        }
        return Ok(serde_json::Value::Null);
    }
    let tab_id = args
        .get("tabId")
        .and_then(|v| v.as_str())
        .ok_or_else(|| "missing tabId".to_string())?
        .to_string();
    let source_ws_id = args
        .get("sourceWsId")
        .and_then(|v| v.as_str())
        .ok_or_else(|| "missing sourceWsId".to_string())?
        .to_string();
    let is_last_tab = args
        .get("isLastTab")
        .and_then(|v| v.as_bool())
        .unwrap_or(false);

    crate::commands::tear_off_hook::start_tab_drag_tracking(
        state.clone(),
        source_label,
        tab_id,
        source_ws_id,
        is_last_tab,
    )?;
    Ok(serde_json::Value::Null)
}

/// `start_tab_drag_tracking` on the blocking pool — it blocks briefly (~ms) on the
/// hook thread's install-ready channel, same rationale as `tear_off_sc_move_handshake`.
pub async fn start_tab_drag_tracking_blocking(
    state: &Arc<AppState>,
    args: &serde_json::Value,
) -> Result<serde_json::Value, String> {
    let (state, args) = (state.clone(), args.clone());
    tokio::task::spawn_blocking(move || start_tab_drag_tracking(&state, &args))
        .await
        .map_err(|e| format!("start_tab_drag_tracking join error: {}", e))?
}

/// `stop_tab_drag_tracking` on the blocking pool too: macOS's stop_active_hook_session
/// blocks on a lock shared with start (#2310), so a fast drag-then-release can't stop
/// the hook before start has installed it. That block belongs on the blocking pool,
/// not an async worker thread.
pub async fn stop_tab_drag_tracking_blocking() -> Result<serde_json::Value, String> {
    tokio::task::spawn_blocking(stop_tab_drag_tracking)
        .await
        .map_err(|e| format!("stop_tab_drag_tracking join error: {}", e))?
}

/// Stop the active tab-drag hook session, if any. Idempotent — also
/// safe to call after the hook already self-uninstalled on mouseup, or
/// after a tear-off handshake superseded the session.
pub fn stop_tab_drag_tracking() -> Result<serde_json::Value, String> {
    crate::commands::tear_off_hook::stop_active_hook_session();
    Ok(serde_json::Value::Null)
}

fn tab_id_arg(args: &serde_json::Value) -> Result<String, String> {
    let id = args.get("tabId").and_then(|v| v.as_str()).ok_or_else(|| "missing tabId".to_string())?;
    Ok(id.to_string())
}

/// The window a tab was let go over says whether it takes it (`tear_off_hook/handover.rs`). Answers whether that still
/// counts.
pub fn answer_tab_drop(args: &serde_json::Value) -> Result<serde_json::Value, String> {
    let taken = args.get("taken").and_then(|v| v.as_bool()).unwrap_or(false);
    let drag = args.get("drag").and_then(|v| v.as_u64()).ok_or_else(|| "missing drag".to_string())?;
    let counts = crate::commands::tear_off_hook::answer_tab_drop(drag, taken);
    Ok(serde_json::json!(counts))
}

/// Whether another window takes the tab that was let go. Waits for that window's answer, so on the blocking pool.
pub async fn tab_drop_taken_blocking(args: &serde_json::Value) -> Result<serde_json::Value, String> {
    let tab_id = tab_id_arg(args)?;
    tokio::task::spawn_blocking(move || crate::commands::tear_off_hook::tab_drop_taken(&tab_id))
        .await
        .map(|taken| serde_json::json!(taken))
        .map_err(|e| format!("tab_drop_taken join error: {}", e))
}

/// Poll state.browsers for `label` until its host's HWND is non-null
/// or the deadline elapses. Returns the HWND as a raw pointer.
/// Releases the browsers mutex between polls so on_after_created can
/// register on the UI thread.
#[cfg(target_os = "windows")]
fn wait_for_browser_hwnd(
    state: &Arc<AppState>,
    label: &str,
    timeout: std::time::Duration,
) -> Option<*mut std::ffi::c_void> {
    let deadline = std::time::Instant::now() + timeout;
    while std::time::Instant::now() < deadline {
        // Phase H.2.b — reducer-aware lookup with fallback.
        if let Some(browser) = state.get_browser(label) {
            if let Some(host) = browser.host() {
                let h = host.window_handle();
                if !h.0.is_null() {
                    return Some(h.0 as *mut std::ffi::c_void);
                }
            }
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    None
}
