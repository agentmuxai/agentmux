// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The size of a sign-in popup's window. Where CEF makes that window itself (Windows) it asks nothing about it, so left
//! alone it comes up at the browser's default size; `on_before_popup` is where its place can be given. Where a pane is a
//! view (macOS), the app makes the window right after that (`on_popup_browser_view_created`), where nobody says any more
//! what the page asked for: the place found first is handed over ([`for_views_window`]).

use std::cell::Cell;

use cef::{Browser, PopupFeatures, Rect, WindowInfo};

use crate::browser_pane::identity::address_for_log;

/// `(x, y, width, height)`, in DIP.
type Area = (i32, i32, i32, i32);

/// The least a sign-in form is given, whatever the page asked for: a form cut off can't be finished.
const LEAST: (i32, i32) = (400, 500);

/// Room for the window's title bar, which comes on top of the size given: without it a tall popup ends under the taskbar.
const TITLE_BAR: i32 = 40;

/// Where a sign-in popup goes in the screen's work area: in the middle, at the size its page `asked` for (each side on
/// its own), else tall and narrower than it is high, as a sign-in form is. It never leaves the work area.
pub(crate) fn sign_in_bounds(work: Area, asked: (Option<i32>, Option<i32>)) -> Area {
    let (wx, wy, ww, wh) = work;
    let part = |of: i32, share: f64| (of as f64 * share).round() as i32;
    let most_h = part(wh, 0.95) - TITLE_BAR;
    let h = asked.1.map_or(most_h, |h| h.max(LEAST.1)).min(most_h);
    let w = asked.0.map_or_else(|| part(ww, 0.55).min(part(h, 0.8)), |w| w.max(LEAST.0)).min(ww);
    (wx + (ww - w) / 2, wy + (wh - h - TITLE_BAR) / 2, w, h)
}

thread_local! {
    /// The place of the sign-in popup being made, from `on_before_popup` until its window is. Both are called on the CEF
    /// UI thread, one popup after the other.
    static PLACED: Cell<Option<Area>> = const { Cell::new(None) };
}

/// Another popup is asked for: a place whose window was never made isn't this one's.
pub(crate) fn begin() {
    PLACED.set(None);
}

/// Where the app opens the window of a popup it makes itself: at the place found for it, else as a sign-in form in the
/// `main` screen's work area. `None` where that isn't known.
pub(crate) fn for_views_window(main: Option<Area>) -> Option<Area> {
    PLACED.take().or_else(|| main.map(|work| sign_in_bounds(work, (None, None))))
}

/// The window CEF is about to make for a popup: what its page asked for, and what CEF was told.
pub(crate) struct NewWindow<'a> {
    pub features: Option<&'a PopupFeatures>,
    pub info: Option<&'a mut WindowInfo>,
}

impl NewWindow<'_> {
    /// Gives the sign-in popup `opener` opens its place, on the opener's screen. Where that screen isn't known (its
    /// work area, on Linux) the browser places and sizes the window itself, as it did. `url` is the popup's address, `block` the pane that opens it.
    pub fn place_sign_in(self, opener: Option<&Browser>, block: &str, url: &str) {
        let side = |set: i32, v: i32| (set != 0 && v > 0).then_some(v);
        let asked = self.features.map_or((None, None), |f| (side(f.width_set, f.width), side(f.height_set, f.height)));
        let at = opener.and_then(middle_of);
        let work = at.and_then(|(x, y)| crate::app::get_monitor_work_area(x, y));
        let bounds = work.map(|work| sign_in_bounds(work, asked));
        PLACED.set(bounds);
        let place = at.zip(bounds).map(|(at, bounds)| in_window_units(bounds, scale_at(at)));
        if let (Some((x, y, width, height)), Some(info)) = (place, self.info) {
            info.bounds = Rect { x, y, width, height };
        }
        tracing::info!(target: "oauth-popup", url = %address_for_log(block, url), ?asked, ?place, "[oauth-popup] step 1/4: on_before_popup: a known provider's sign-in, allowing a native CEF child popup");
    }
}

/// `area` in the units a new window's place is given in, on a screen shown at `scale`: CEF reads it in screen pixels on
/// Windows, where a display at 125% would else open the window a fifth too small and off the middle.
fn in_window_units((x, y, w, h): Area, scale: f32) -> Area {
    let to = |v: i32| (v as f32 * scale).round() as i32;
    (to(x), to(y), to(w), to(h))
}

/// The scale of the screen at `at` for [`in_window_units`].
#[cfg(target_os = "windows")]
fn scale_at(at: (i32, i32)) -> f32 {
    crate::app::dpi_scale_at(at.0, at.1)
}

#[cfg(not(target_os = "windows"))]
fn scale_at(_: (i32, i32)) -> f32 {
    1.0
}

/// The middle of the opener's window, as [`crate::app::get_monitor_work_area`] takes a point: a corner of a maximised window
/// lies outside its own screen. A pane is a child window on Windows, and a view of its window elsewhere.
#[cfg(target_os = "windows")]
fn middle_of(browser: &Browser) -> Option<(i32, i32)> {
    use cef::{ImplBrowser, ImplBrowserHost};
    use windows_sys::Win32::{Foundation::RECT, UI::WindowsAndMessaging::GetWindowRect};
    let hwnd = browser.host()?.window_handle().0;
    let mut r = RECT { left: 0, top: 0, right: 0, bottom: 0 };
    // SAFETY: a window handle CEF gave for a live browser, and a rect of ours to write to.
    (unsafe { GetWindowRect(hwnd as _, &mut r) } != 0).then_some(((r.left + r.right) / 2, (r.top + r.bottom) / 2))
}

#[cfg(not(target_os = "windows"))]
fn middle_of(browser: &Browser) -> Option<(i32, i32)> {
    use cef::{browser_view_get_for_browser, ImplView};
    let r = browser_view_get_for_browser(Some(&mut browser.clone()))?.window()?.bounds();
    Some((r.x + r.width / 2, r.y + r.height / 2))
}

#[cfg(test)]
mod tests {
    use super::*;

    const SCREEN: Area = (0, 0, 1920, 1040);

    #[test]
    fn a_window_on_a_scaled_screen_is_as_large_as_on_any_other_and_in_its_middle() {
        // A 2560x1380 work area at 125%.
        let place = sign_in_bounds((0, 0, 2048, 1104), (Some(520), Some(640)));
        assert_eq!(in_window_units(place, 1.25), (955, 265, 650, 800));
        assert_eq!(in_window_units(place, 1.0), place);
    }

    #[test]
    fn a_window_the_app_makes_opens_at_the_place_found_for_it_and_no_other_popup_gets_that_place() {
        let asked = sign_in_bounds(SCREEN, (Some(500), Some(640)));
        let tall = Some(sign_in_bounds(SCREEN, (None, None)));
        PLACED.set(Some(asked));
        assert_eq!(for_views_window(Some(SCREEN)), Some(asked));
        assert_eq!(for_views_window(Some(SCREEN)), tall, "it is given once");
        // Its window was never made, and another popup is asked for.
        PLACED.set(Some(asked));
        begin();
        assert_eq!(for_views_window(Some(SCREEN)), tall);
        assert_eq!(for_views_window(None), None);
    }

    #[test]
    fn a_sign_in_window_is_tall_and_in_the_middle() {
        let (x, y, w, h) = sign_in_bounds(SCREEN, (None, None));
        assert_eq!((w, h), (758, 948));
        assert_eq!((x, y), (581, 26));
        assert!(y + h + TITLE_BAR <= SCREEN.3, "the title bar is counted too");
        // A narrow screen, and one that doesn't start at 0.
        let (x, y, w, h) = sign_in_bounds((1920, 40, 1000, 1900), (None, None));
        assert!(w == 550 && h == 1765 && x == 2145 && y == 87, "{x} {y} {w} {h}");
    }

    #[test]
    fn the_size_the_page_asked_for_is_kept_when_a_form_fits_in_it_and_the_screen_holds_it() {
        let (x, y, w, h) = sign_in_bounds(SCREEN, (Some(500), Some(650)));
        assert_eq!((x, y, w, h), (710, 175, 500, 650));
        let (_, _, w, h) = sign_in_bounds(SCREEN, (Some(1), Some(1)));
        assert_eq!((w, h), LEAST);
        let (x, y, w, h) = sign_in_bounds(SCREEN, (Some(9000), Some(9000)));
        assert_eq!((x, y, w, h), (0, 26, 1920, 948));
        assert_eq!(sign_in_bounds(SCREEN, (Some(500), None)).2, 500);
    }
}
