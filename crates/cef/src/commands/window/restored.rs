// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Reopening the last session's other windows where they were
//! (`docs/specs/SPEC_UPGRADE_FOR_USERS_AND_AGENTS_2026_10_15.md` §6.1; srv
//! `session_windows.rs` rebuilds their workspaces, the main window's frontend
//! asks for each one here).

use std::sync::Arc;

use agentmux_common::ipc::Rect;
use serde_json::json;

use crate::state::AppState;

/// A saved window rect, `(x, y, width, height)` in physical pixels, when the
/// request carries a whole one with a real size.
#[cfg_attr(not(any(target_os = "windows", target_os = "macos")), allow(dead_code))]
fn saved_rect(args: &serde_json::Value) -> Option<(i32, i32, i32, i32)> {
    let get = |k: &str| args.get(k).and_then(|v| v.as_i64()).and_then(|v| i32::try_from(v).ok());
    let rect = (get("x")?, get("y")?, get("width")?, get("height")?);
    (rect.2 > 0 && rect.3 > 0).then_some(rect)
}

/// Whether the physical point `(x, y)` is on a monitor that is connected now.
#[cfg(target_os = "windows")]
fn on_a_monitor(x: i32, y: i32) -> bool {
    use windows_sys::Win32::Graphics::Gdi::{MonitorFromPoint, MONITOR_DEFAULTTONULL};
    let pt = windows_sys::Win32::Foundation::POINT { x, y };
    !unsafe { MonitorFromPoint(pt, MONITOR_DEFAULTTONULL) }.is_null()
}

/// A rect a window is to be recreated at, as a new window is placed with it. On Windows it is `GetWindowRect`'s, in
/// physical pixels, and placing is in DIP; elsewhere it already is what placing takes (macOS rows hold points).
pub(super) fn as_placed(rect: Option<Rect>) -> Option<Rect> {
    #[cfg(target_os = "windows")]
    return rect.and_then(|r| in_dip(r, |x, y| on_a_monitor(x, y).then(|| crate::app::dpi_scale_at(x, y))));
    #[cfg(not(target_os = "windows"))]
    rect
}

/// `rect`, in physical pixels, as DIP on the monitor that holds its centre. `None` when none does (`scale_at` answers
/// `None` off every monitor: one unplugged since, or a minimized window's rect), so the window takes the default place.
#[cfg(any(target_os = "windows", test))]
fn in_dip(rect: Rect, scale_at: impl Fn(i32, i32) -> Option<f32>) -> Option<Rect> {
    let (width, height) = (rect.right - rect.left, rect.bottom - rect.top);
    let scale = scale_at(rect.left + width / 2, rect.top + height / 2)?;
    let dip = |v: i32| (v as f32 / scale).round() as i32;
    let (left, top) = (dip(rect.left), dip(rect.top));
    Some(Rect { left, top, right: left + dip(width), bottom: top + dip(height) })
}

/// `open_restored_window`: open a window onto `workspace_id`, a workspace a
/// session restore rebuilt, at its saved position and size (`x`, `y`, `width`,
/// `height`). Those come from srv's window row as `GetWindowRect` reported
/// them, in physical pixels; a new window is placed in DIP, so they are scaled
/// by the monitor the window was on. When that spot is on no monitor now (one
/// unplugged since), or there is no saved size, or off Windows, the window
/// opens where a new window goes.
pub fn open_restored_window(state: &Arc<AppState>, args: &serde_json::Value) -> Result<serde_json::Value, String> {
    let workspace_id = args
        .get("workspace_id")
        .and_then(|v| v.as_str())
        .filter(|ws| super::creation::is_object_id(ws))
        .ok_or("open_restored_window: invalid workspace_id")?;
    #[cfg(target_os = "windows")]
    if let Some((x, y, w, h)) = saved_rect(args).filter(|&(x, y, _, _)| on_a_monitor(x, y)) {
        let scale = crate::app::dpi_scale_at(x, y);
        let dip = |v: i32| (v as f32 / scale).round() as i64;
        tracing::info!(workspace_id, x, y, w, h, scale, "[window] reopening a restored window where it was");
        return crate::commands::drag::open_window_at_position(
            state,
            &json!({
                "workspaceId": workspace_id,
                "width": dip(w),
                "height": dip(h),
                "tabAnchorX": dip(x),
                "tabAnchorY": dip(y),
            }),
        );
    }
    // macOS: the row holds points (DIP), what CEF Views reports and takes, so there is no scale.
    // Whether a display still has that spot is checked where the window is built, on the UI thread
    // (`keep_on_a_display`), for this window only: a pool window is parked off screen on purpose.
    #[cfg(target_os = "macos")]
    if let Some((x, y, w, h)) = saved_rect(args) {
        tracing::info!(workspace_id, x, y, w, h, "[window] reopening a restored window where it was");
        return crate::commands::drag::open_window_at_position(
            state,
            &json!({
                "workspaceId": workspace_id,
                "width": w,
                "height": h,
                "tabAnchorX": x,
                "tabAnchorY": y,
                "keepOnADisplay": true,
            }),
        );
    }
    super::open_new_window(state, &json!({ "workspace_id": workspace_id }))
}

/// Where a window about to be built goes: `rect` (`x, y, width, height`) when its centre is on a
/// display now, else the default top-left, so a window saved on a display that has been unplugged
/// since is not opened off screen. `display_at` answers for a point, `None` off every display.
#[cfg(any(target_os = "macos", test))]
pub(crate) fn keep_on_a_display(
    rect: (i32, i32, i32, i32),
    display_at: impl Fn(i32, i32) -> Option<(i32, i32, i32, i32)>,
) -> (i32, i32, i32, i32) {
    let (x, y, w, h) = rect;
    if display_at(x + w / 2, y + h / 2).is_some() {
        rect
    } else {
        (100, 100, w, h)
    }
}

#[cfg(test)]
mod tests {
    use super::{in_dip, keep_on_a_display, saved_rect, Rect};
    use serde_json::json;

    #[test]
    fn a_recreated_window_is_placed_in_dip() {
        let rect = Rect { left: 600, top: 100, right: 1800, bottom: 900 };
        let at_125 = in_dip(rect, |x, y| ((x, y) == (1200, 500)).then_some(1.25)).unwrap();
        assert_eq!((at_125.left, at_125.top, at_125.right, at_125.bottom), (480, 80, 1440, 720), "960x640 at (480,80)");
        let at_100 = in_dip(rect, |_, _| Some(1.0)).unwrap();
        assert_eq!((at_100.left, at_100.top, at_100.right, at_100.bottom), (600, 100, 1800, 900));
    }

    #[test]
    fn a_rect_on_no_monitor_takes_the_default_place() {
        // Where Windows puts a minimized window.
        let parked = Rect { left: -32000, top: -32000, right: -31840, bottom: -31972 };
        assert!(in_dip(parked, |x, y| (x >= 0 && y >= 0).then_some(1.5)).is_none());
    }

    #[test]
    fn only_a_whole_rect_with_a_size_is_used() {
        assert_eq!(saved_rect(&json!({ "x": -1920, "y": 40, "width": 1200, "height": 800 })), Some((-1920, 40, 1200, 800)));
        assert_eq!(saved_rect(&json!({ "x": 0, "y": 0, "width": 0, "height": 0 })), None, "a window row never placed");
        assert_eq!(saved_rect(&json!({ "x": 10, "y": 20 })), None);
        assert_eq!(saved_rect(&json!({ "x": 10, "y": 20, "width": 1e12, "height": 800 })), None);
    }

    #[test]
    fn a_window_on_a_gone_display_goes_to_the_default_place() {
        let only_primary = |x: i32, y: i32| (0..1440).contains(&x).then_some(()).filter(|_| (0..900).contains(&y)).map(|_| (0, 0, 1440, 876));
        assert_eq!(keep_on_a_display((300, 200, 1200, 800), only_primary), (300, 200, 1200, 800));
        // Saved on a second display to the left, unplugged since.
        assert_eq!(keep_on_a_display((-1800, 50, 1200, 800), only_primary), (100, 100, 1200, 800));
    }
}
