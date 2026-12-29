// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Where a window goes on Windows, in the physical pixels of the desktop: what `GetWindowRect` reports, what a window's
//! row keeps and what `SetWindowPos` takes. A new CEF Views window is built in DIP, and with monitors at different
//! scales a rect divided by one monitor's scale is not always that monitor's DIP place. So a new window is built at
//! that estimate and then put where it belongs in pixels (`live::place_created_window`).

use agentmux_common::ipc::Rect;

use crate::commands::tear_monitors::{Area, Screen};
use crate::commands::window_pool::clamp_rect_within;

/// How far a saved window may hang over its work area and still be put back exactly there: a window snapped to an edge
/// reaches a few pixels past it with its invisible resize border.
const SNAP_OVERHANG: i32 = 16;

/// The monitor that holds the centre of `area`, `None` when none does: one unplugged since, or a window that is
/// minimized or parked off screen. The centre, since a maximized window's corner lies on the neighbouring monitor.
pub(crate) fn holding(screens: &[Screen], (x, y, w, h): Area) -> Option<Screen> {
    on(screens, (x + w / 2, y + h / 2))
}

fn on(screens: &[Screen], (x, y): (i32, i32)) -> Option<Screen> {
    screens.iter().copied().find(|s| {
        let (left, top, width, height) = s.bounds;
        x >= left && x < left + width && y >= top && y < top + height
    })
}

/// Where a window with a saved place goes, and on which monitor: where it was, moved and shrunk only if it hangs off
/// the work area by more than `SNAP_OVERHANG` or is larger than it (maximized). `None` when its monitor is gone.
pub(crate) fn restored_place(saved: Area, screens: &[Screen]) -> Option<(Area, Screen)> {
    let screen = holding(screens, saved)?;
    let ((x, y, w, h), (left, top, width, height)) = (saved, screen.work);
    let maximized = w > width && h > height;
    let near = x >= left - SNAP_OVERHANG
        && y >= top - SNAP_OVERHANG
        && x + w <= left + width + SNAP_OVERHANG
        && y + h <= top + height + SNAP_OVERHANG;
    let place = if near && !maximized { saved } else { clamp_rect_within(x, y, w, h, left, top, width, height) };
    Some((place, screen))
}

/// Where a window with no saved place goes, whole inside a work area: down and right of `open`, a window of ours, on
/// its monitor; with none on a monitor, centred on the primary. 70% of the work area in size. `None` without monitors.
pub(crate) fn default_place(open: Option<Area>, screens: &[Screen]) -> Option<(Area, Screen)> {
    let open = open.and_then(|area| Some((area, holding(screens, area)?)));
    let screen = open.map(|(_, s)| s).or_else(|| on(screens, (0, 0))).or_else(|| screens.first().copied())?;
    let (left, top, width, height) = screen.work;
    let (w, h) = (width * 7 / 10, height * 7 / 10);
    let (x, y) = match open {
        Some(((x, y, _, _), _)) => (x + 30, y + 30),
        None => (left + (width - w) / 2, top + (height - h) / 2),
    };
    Some((clamp_rect_within(x, y, w, h, left, top, width, height), screen))
}

/// The place of a new window: its saved one if it has one on a monitor that is here, else the default. In DIP to build
/// it with, and in pixels to put it at.
pub(crate) fn plan(saved: Option<Rect>, open: Option<Area>, screens: &[Screen]) -> Option<(Rect, Area)> {
    let saved = saved.map(|r| (r.left, r.top, r.right - r.left, r.bottom - r.top));
    let (pixels, screen) = saved.and_then(|s| restored_place(s, screens)).or_else(|| default_place(open, screens))?;
    let (left, top, width, height) = in_dip(pixels, screen.scale);
    Some((Rect { left, top, right: left + width, bottom: top + height }, pixels))
}

/// `area` of a monitor at `scale`, as DIP.
pub(crate) fn in_dip((x, y, w, h): Area, scale: f64) -> Area {
    let dip = |v: i32| (v as f64 / scale).round() as i32;
    (dip(x), dip(y), dip(w), dip(h))
}

#[cfg(target_os = "windows")]
pub(crate) use live::{for_new_window, open_window_area, open_window_on, place_created_window, place_when_created};

#[cfg(target_os = "windows")]
mod live {
    use std::collections::HashMap;
    use std::sync::{Arc, LazyLock, Mutex};

    use agentmux_common::ipc::Rect;
    use windows_sys::Win32::Foundation::{HWND, RECT};
    use windows_sys::Win32::UI::WindowsAndMessaging::{GetWindowRect, SetWindowPos, SWP_NOACTIVATE, SWP_NOZORDER};

    use super::{in_dip, plan, Area, Screen};
    use crate::state::AppState;

    /// The windows about to be built that have a place in pixels, by label.
    static WAITING: LazyLock<Mutex<HashMap<String, Area>>> = LazyLock::new(Default::default);

    /// `label`'s window, about to be built, goes at `pixels`.
    pub(crate) fn place_when_created(label: &str, pixels: Area) {
        WAITING.lock().unwrap_or_else(|p| p.into_inner()).insert(label.to_string(), pixels);
    }

    /// `label`'s window has just been built (UI thread): put it at its place in pixels, if it has one.
    pub(crate) fn place_created_window(label: &str, hwnd: HWND) {
        let Some((x, y, w, h)) = WAITING.lock().unwrap_or_else(|p| p.into_inner()).remove(label) else {
            return;
        };
        // A test build's windows stay off screen.
        if agentmux_common::test_offscreen::active() {
            return;
        }
        let put = || unsafe { SetWindowPos(hwnd, std::ptr::null_mut(), x, y, w, h, SWP_NOZORDER | SWP_NOACTIVATE) };
        put();
        // Arriving on a monitor at another scale, the window resizes itself for it: put it once more.
        let mut now: RECT = unsafe { std::mem::zeroed() };
        unsafe { GetWindowRect(hwnd, &mut now) };
        if (now.left, now.top, now.right - now.left, now.bottom - now.top) != (x, y, w, h) {
            put();
        }
        tracing::info!(label, x, y, w, h, "[window] placed");
    }

    /// [`plan`] for a window `open_window_with_kind` is about to build: the rect to build it with, in DIP.
    pub(crate) fn for_new_window(label: &str, saved: Option<Rect>) -> Option<Rect> {
        let (dip, pixels) = plan(saved, open_window_area(), &crate::app::all_screens())?;
        place_when_created(label, pixels);
        Some(dip)
    }

    /// A window of ours that is open, as `(x, y, width, height)` in pixels.
    pub(crate) fn open_window_area() -> Option<Area> {
        unsafe {
            let hwnd = crate::commands::window::find_own_top_level_window();
            let mut r: RECT = std::mem::zeroed();
            (!hwnd.is_null() && GetWindowRect(hwnd, &mut r) != 0)
                .then(|| (r.left, r.top, r.right - r.left, r.bottom - r.top))
        }
    }

    /// Open a window onto `workspace_id` at `pixels`, a place on `screen`.
    pub(crate) fn open_window_on(
        state: &Arc<AppState>,
        workspace_id: &str,
        (pixels, screen): (Area, Screen),
    ) -> Result<serde_json::Value, String> {
        let (x, y, width, height) = in_dip(pixels, screen.scale);
        let args = serde_json::json!({
            "workspaceId": workspace_id,
            "width": width,
            "height": height,
            "tabAnchorX": x,
            "tabAnchorY": y,
        });
        crate::commands::drag::open_window_placed(state, &args, Some(pixels))
    }
}

#[cfg(test)]
mod tests {
    use super::{default_place, plan, restored_place, Area, Rect, Screen};

    /// A 3840 by 2160 primary at 125% with a taskbar below.
    const PRIMARY: Screen = Screen { bounds: (0, 0, 3840, 2160), work: (0, 0, 3840, 2100), scale: 1.25 };
    /// Above it, at 100%: negative y.
    const ABOVE: Screen = Screen { bounds: (0, -1440, 2560, 1440), work: (0, -1440, 2560, 1400), scale: 1.0 };
    const BOTH: [Screen; 2] = [PRIMARY, ABOVE];

    fn inside((x, y, w, h): Area, (left, top, width, height): Area) -> bool {
        x >= left && y >= top && x + w <= left + width && y + h <= top + height
    }

    /// A maximized window's corner is on the monitor beside its own, and a cascade from it must not follow it there.
    #[test]
    fn a_default_place_lies_inside_the_work_area_of_the_open_windows_monitor() {
        for (open, screen) in [((-7, -1447, 2574, 1414), ABOVE), ((-7, -7, 3854, 2114), PRIMARY), ((2000, -300, 1600, 900), PRIMARY)] {
            let (place, on) = default_place(Some(open), &BOTH).unwrap();
            assert_eq!(on, screen, "cascading from {open:?}");
            assert!(inside(place, screen.work), "{place:?} is not inside {:?}", screen.work);
        }
    }

    #[test]
    fn with_no_window_on_a_monitor_the_default_is_centred_on_the_primary() {
        // None open, and one parked off screen.
        for open in [None, Some((-32000, -32000, 1200, 800))] {
            assert_eq!(default_place(open, &[ABOVE, PRIMARY]), Some(((576, 315, 2688, 1470), PRIMARY)));
        }
        assert_eq!(default_place(None, &[]), None);
    }

    /// The DIP a window is built with is that of its own monitor's scale; the pixels are exact.
    #[test]
    fn a_window_is_built_in_dip_and_put_in_pixels() {
        let saved = Rect { left: 600, top: 100, right: 1800, bottom: 900 };
        let (dip, pixels) = plan(Some(saved), None, &BOTH).unwrap();
        assert_eq!((dip.left, dip.top, dip.right, dip.bottom), (480, 80, 1440, 720));
        assert_eq!(pixels, (600, 100, 1200, 800));
    }

    #[test]
    fn a_window_comes_back_exactly_where_it_was_on_either_monitor() {
        // Plain, on the monitor above, and snapped to the right half with its resize border past the edges.
        for saved in [(300, -1200, 1200, 800), (1913, 0, 1934, 2107)] {
            assert_eq!(restored_place(saved, &BOTH).unwrap().0, saved);
        }
    }

    #[test]
    fn a_maximized_window_fills_its_own_monitor() {
        assert_eq!(restored_place((-7, -1447, 2574, 1414), &BOTH), Some((ABOVE.work, ABOVE)));
    }

    #[test]
    fn a_window_hanging_off_its_monitor_is_pulled_back() {
        let (place, on) = restored_place((1700, -1200, 1200, 800), &BOTH).unwrap();
        assert_eq!((place, on), ((1360, -1200, 1200, 800), ABOVE));
    }

    #[test]
    fn a_window_whose_monitor_is_gone_takes_the_default_place() {
        let saved = Rect { left: 300, top: -1200, right: 1500, bottom: -400 };
        assert_eq!(restored_place((300, -1200, 1200, 800), &[PRIMARY]), None);
        assert_eq!(plan(Some(saved), None, &[PRIMARY]).unwrap().1, (576, 315, 2688, 1470));
    }
}
