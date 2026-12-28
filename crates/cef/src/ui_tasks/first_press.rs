// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! macOS: what the first press on a window that is not in front does. It brings the window forward, and macOS asks the
//! view under the pointer whether it wants the press as well (`acceptsFirstMouse:`). Chromium's page view answers no,
//! and macOS then takes the press for a move of the window. That is right for a page, so that a click meant to bring a
//! window forward presses nothing in it. In Chrome the tabs are no part of the page and take the press; here they are,
//! so the page says where they are (`set_tab_areas`) and the answer is yes there, and yes in a browser pane's own
//! window. Everywhere else it is Chromium's own.

use std::collections::HashMap;
use std::sync::Mutex;

/// A window's tabs as its page last reported them, in CSS pixels from the top left corner of a page of this size.
#[derive(Clone, Debug, PartialEq, serde::Deserialize)]
pub(crate) struct TabAreas {
    width: f64,
    height: f64,
    /// Each tab, up to its close button: left, top, width, height.
    tabs: Vec<(f64, f64, f64, f64)>,
}

/// By window label.
static REPORTED: Mutex<Option<HashMap<String, TabAreas>>> = Mutex::new(None);

fn reported<T>(with: impl FnOnce(&mut HashMap<String, TabAreas>) -> T) -> T {
    with(REPORTED.lock().unwrap_or_else(|e| e.into_inner()).get_or_insert_with(HashMap::new))
}

/// The page of window `label` says where its tabs are.
pub(crate) fn report(label: &str, areas: TabAreas) {
    reported(|all| all.insert(label.to_string(), areas));
}

/// Window `label` is gone, or loads its page anew: where its tabs are is not known.
pub(crate) fn forget(label: &str) {
    reported(|all| all.remove(label));
}

/// Whether the point, from the top left corner of a page view of this size, is on a tab of window `label`. A report made
/// for another size of the page is out of date: the window was resized, went full screen, or the page was zoomed.
pub(crate) fn on_a_tab(label: &str, (view_width, view_height): (f64, f64), (x, y): (f64, f64)) -> bool {
    let same = |a: f64, b: f64| (a - b).abs() < 1.0;
    reported(|all| {
        all.get(label).is_some_and(|page| {
            same(page.width, view_width)
                && same(page.height, view_height)
                && page.tabs.iter().any(|&(left, top, width, height)| {
                    x >= left && x < left + width && y >= top && y < top + height
                })
        })
    })
}

#[cfg(target_os = "macos")]
pub(crate) use answer::answer_for_page_views;

#[cfg(target_os = "macos")]
mod answer {
    use super::on_a_tab;
    use crate::state::AppState;
    use crate::ui_tasks::{is_tagged_pane_overlay, ns_window_of_view};
    use cef::ImplWindow;
    use std::ffi::c_void;
    use std::sync::{Arc, OnceLock, Weak};

    type Id = *mut c_void;
    type Sel = *const c_void;
    /// `-(BOOL)acceptsFirstMouse:(NSEvent *)event`
    type AcceptsFirstMouse = extern "C" fn(Id, Sel, Id) -> u8;

    extern "C" {
        fn objc_msgSend();
        #[cfg(target_arch = "x86_64")]
        fn objc_msgSend_stret();
        fn sel_registerName(name: *const i8) -> Sel;
        fn objc_getClass(name: *const i8) -> Id;
        fn class_getInstanceMethod(cls: Id, sel: Sel) -> Id;
        fn method_getImplementation(method: Id) -> *const c_void;
        fn method_setImplementation(method: Id, imp: *const c_void) -> *const c_void;
    }

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct Point {
        x: f64,
        y: f64,
    }

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct Rect {
        origin: Point,
        size: Point,
    }

    static STATE: OnceLock<Weak<AppState>> = OnceLock::new();
    static CHROMIUMS_OWN: OnceLock<usize> = OnceLock::new();

    /// Has every page view of the app answer as this file says. Does nothing after the first time.
    pub(crate) fn answer_for_page_views(state: &Arc<AppState>) {
        STATE.get_or_init(|| Arc::downgrade(state));
        CHROMIUMS_OWN.get_or_init(|| unsafe {
            let class = objc_getClass(c"RenderWidgetHostViewCocoa".as_ptr() as _);
            let method = if class.is_null() {
                std::ptr::null_mut()
            } else {
                class_getInstanceMethod(class, sel_registerName(c"acceptsFirstMouse:".as_ptr() as _))
            };
            if method.is_null() {
                tracing::warn!("[press] no page view class to answer a first press for");
                return 0;
            }
            // Read before it is replaced: a press may ask on the UI thread between the two.
            let own = method_getImplementation(method) as usize;
            method_setImplementation(method, accepts_first_mouse as *const c_void);
            own
        });
    }

    extern "C" fn accepts_first_mouse(view: Id, cmd: Sel, event: Id) -> u8 {
        let window = ns_window_of_view(view);
        if is_tagged_pane_overlay(window) {
            return 1;
        }
        if !event.is_null() && is_on_a_tab(view, window, event) {
            tracing::info!(window = window as usize, "[press] a first press on a tab: the page takes it");
            return 1;
        }
        match CHROMIUMS_OWN.get() {
            Some(&own) if own != 0 => unsafe { std::mem::transmute::<usize, AcceptsFirstMouse>(own)(view, cmd, event) },
            _ => 0,
        }
    }

    fn is_on_a_tab(view: Id, window: Id, event: Id) -> bool {
        let Some(state) = STATE.get().and_then(Weak::upgrade) else { return false };
        // Not waited for: a press that can't be placed now brings the window forward, as anywhere else on the page.
        let label = state.windows.try_lock().and_then(|windows| {
            windows.iter().find(|(_, w)| ns_window_of_view(w.window_handle() as Id) == window).map(|(label, _)| label.clone())
        });
        label.is_some_and(|label| {
            let (size, point) = unsafe { place_in(view, event) };
            on_a_tab(&label, size, point)
        })
    }

    /// The view's size, and where the event is in it, from its top left corner.
    unsafe fn place_in(view: Id, event: Id) -> ((f64, f64), (f64, f64)) {
        let point_of: extern "C" fn(Id, Sel) -> Point = std::mem::transmute(objc_msgSend as *const c_void);
        let convert: extern "C" fn(Id, Sel, Point, Id) -> Point = std::mem::transmute(objc_msgSend as *const c_void);
        let flag: extern "C" fn(Id, Sel) -> i8 = std::mem::transmute(objc_msgSend as *const c_void);
        #[cfg(target_arch = "x86_64")]
        let rect_of: extern "C" fn(Id, Sel) -> Rect = std::mem::transmute(objc_msgSend_stret as *const c_void);
        #[cfg(not(target_arch = "x86_64"))]
        let rect_of: extern "C" fn(Id, Sel) -> Rect = std::mem::transmute(objc_msgSend as *const c_void);
        let sel = |name: &std::ffi::CStr| sel_registerName(name.as_ptr() as _);

        let in_window = point_of(event, sel(c"locationInWindow"));
        // From the window's coordinates: that is what no view (nil) means here.
        let at = convert(view, sel(c"convertPoint:fromView:"), in_window, std::ptr::null_mut());
        let Rect { origin, size } = rect_of(view, sel(c"bounds"));
        let from_bottom = at.y - origin.y;
        let y = if flag(view, sel(c"isFlipped")) != 0 { from_bottom } else { size.y - from_bottom };
        ((size.x, size.y), (at.x - origin.x, y))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PAGE: (f64, f64) = (1200.0, 800.0);

    /// Two tabs up to their close buttons, 6 px below the top, with the window's own buttons before them and the free
    /// strip after them.
    fn two_tabs() -> TabAreas {
        serde_json::from_value(serde_json::json!({
            "width": 1200, "height": 800, "tabs": [[80, 6, 126, 28], [231, 6, 165.5, 28]],
        }))
        .unwrap()
    }

    #[test]
    fn only_a_press_on_a_tab_is_the_pages() {
        report("only-tabs", two_tabs());
        let on = |x, y| on_a_tab("only-tabs", PAGE, (x, y));
        assert!(on(81.0, 7.0) && on(155.0, 20.0) && on(205.0, 33.0), "the first tab");
        assert!(on(390.0, 20.0), "the second tab");
        assert!(!on(215.0, 20.0) && !on(410.0, 20.0), "their close buttons: that press only brings the window forward");
        assert!(!on(230.5, 20.0), "between the two");
        assert!(!on(40.0, 20.0), "the window's own buttons");
        assert!(!on(700.0, 20.0), "the free part of the strip still moves the window");
        assert!(!on(155.0, 3.0) && !on(155.0, 36.0), "above and below the tabs");
        assert!(!on(155.0, 780.0), "as far from the bottom as the tab is from the top");
    }

    #[test]
    fn where_the_tabs_are_counts_only_for_the_page_as_it_was() {
        report("sizes", two_tabs());
        assert!(on_a_tab("sizes", (1200.4, 799.6), (155.0, 20.0)), "a page is a whole number of pixels, its view need not be");
        assert!(!on_a_tab("sizes", (1300.0, 800.0), (155.0, 20.0)), "wider");
        assert!(!on_a_tab("sizes", (1200.0, 1080.0), (155.0, 20.0)), "taller, or in full screen");
        assert!(!on_a_tab("sizes", (2400.0, 1600.0), (155.0, 20.0)), "zoomed: the page has half the pixels of its view");
    }

    #[test]
    fn a_window_that_has_not_said_takes_none() {
        assert!(!on_a_tab("never-heard-of", PAGE, (155.0, 20.0)));
        report("reloads", two_tabs());
        assert!(on_a_tab("reloads", PAGE, (155.0, 20.0)));
        assert!(!on_a_tab("another", PAGE, (155.0, 20.0)), "each window for itself");
        forget("reloads");
        assert!(!on_a_tab("reloads", PAGE, (155.0, 20.0)));
    }

    #[test]
    fn the_last_report_is_the_one_that_counts() {
        report("moves", two_tabs());
        report("moves", TabAreas { width: 1200.0, height: 800.0, tabs: vec![(80.0, 6.0, 60.0, 28.0)] });
        assert!(on_a_tab("moves", PAGE, (100.0, 20.0)));
        assert!(!on_a_tab("moves", PAGE, (300.0, 20.0)), "that tab is closed");
    }
}
