// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Says so in the log when a browser pane's window flips between two places (A, B, A, B).
//!
//! A page that jumps by a pixel or two leaves nothing to read afterwards: pane resizes are logged at debug. The
//! pane's window procedure hands every new place of the window here, whoever moved it, with the rect the pane's
//! page last sent beside it. A report whose two page rects differ started with AgentMux's page; one whose page
//! rects are the same did not. It watches the window only: a page whose viewport changes inside a window that
//! stays put says nothing here.

use std::collections::HashMap;
use std::time::{Duration, Instant};

/// `(x, y, width, height)` in the parent window's pixels.
pub(crate) type PlacedRect = (i32, i32, i32, i32);

/// A, B, A, B counts only when the last three of them follow the first within this.
const WITHIN: Duration = Duration::from_secs(1);

/// At most one report for a pane in this long.
const QUIET: Duration = Duration::from_secs(60);

/// A window at or left of this is parked off screen (a hidden tab's page), not placed.
const PARKED_X: i32 = -10_000;

/// One place a pane's window has been.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Seen {
    at: Instant,
    rect: PlacedRect,
    page: Option<PlacedRect>,
}

/// The two places a pane's window is flipping between, and the page's rect at each.
#[derive(Debug, PartialEq)]
pub(crate) struct Flip {
    pub a: PlacedRect,
    pub b: PlacedRect,
    pub page_a: Option<PlacedRect>,
    pub page_b: Option<PlacedRect>,
}

#[derive(Default)]
struct Pane {
    /// The last three places, newest first.
    last: [Option<Seen>; 3],
    reported: Option<Instant>,
}

/// The recent places of each pane's window, by the window's handle.
#[derive(Default)]
pub(crate) struct Flips(HashMap<isize, Pane>);

impl Flips {
    /// Window `window` is at `rect` as of `now`, its page's last sent rect being `page`. Returns the flip when this
    /// place completes one that is due a report. A collapsed or parked window is not a place: showing and hiding a
    /// pane is not a flip.
    pub(crate) fn placed(
        &mut self,
        window: isize,
        rect: PlacedRect,
        page: Option<PlacedRect>,
        now: Instant,
    ) -> Option<Flip> {
        let (x, _, width, height) = rect;
        if width <= 0 || height <= 0 || x <= PARKED_X {
            return None;
        }
        let pane = self.0.entry(window).or_default();
        // A move and a size message for one change give the same place twice.
        if pane.last[0].is_some_and(|s| s.rect == rect) {
            return None;
        }
        let [one, two, three] = pane.last;
        let seen = Seen {
            at: now,
            rect,
            page,
        };
        pane.last = [Some(seen), one, two];
        let (one, two, three) = (one?, two?, three?);
        let flipped =
            rect == two.rect && one.rect == three.rect && now.duration_since(three.at) <= WITHIN;
        let due = pane
            .reported
            .is_none_or(|at| now.duration_since(at) >= QUIET);
        if !flipped || !due {
            return None;
        }
        pane.reported = Some(now);
        Some(Flip {
            a: rect,
            b: one.rect,
            page_a: page,
            page_b: one.page,
        })
    }

    /// The window is gone.
    pub(crate) fn forget(&mut self, window: isize) {
        self.0.remove(&window);
    }
}

#[cfg(target_os = "windows")]
static FLIPS: std::sync::LazyLock<parking_lot::Mutex<Flips>> =
    std::sync::LazyLock::new(Default::default);

/// Pane wrapper `hwnd` got a move or a size message: note where it is now, and log a flip. UI thread only (the
/// wrapper's window procedure). Costs nothing while a window stays where it is: no message, no call.
#[cfg(target_os = "windows")]
pub(crate) fn window_placed(hwnd: *mut std::ffi::c_void) {
    use windows_sys::Win32::Foundation::{POINT, RECT};
    use windows_sys::Win32::Graphics::Gdi::MapWindowPoints;
    use windows_sys::Win32::UI::HiDpi::GetDpiForWindow;
    use windows_sys::Win32::UI::WindowsAndMessaging::{GetParent, GetWindowRect};

    let mut r = RECT {
        left: 0,
        top: 0,
        right: 0,
        bottom: 0,
    };
    // SAFETY: `hwnd` is the window whose own procedure is running.
    let parent = unsafe { GetParent(hwnd) };
    if parent.is_null() || unsafe { GetWindowRect(hwnd, &mut r) } == 0 {
        return;
    }
    // SAFETY: a RECT is the two POINTs the call maps in place.
    unsafe {
        MapWindowPoints(
            std::ptr::null_mut(),
            parent,
            &mut r as *mut RECT as *mut POINT,
            2,
        )
    };
    let rect = (r.left, r.top, r.right - r.left, r.bottom - r.top);

    let Some(pane) = super::wrapper::label_of(hwnd as isize) else {
        return;
    };
    let page = crate::browser_panes::bounds::page_rect(&pane);
    let flip = FLIPS.lock().placed(
        hwnd as isize,
        rect,
        page.as_ref().map(|(_, r)| *r),
        Instant::now(),
    );
    let Some(flip) = flip else { return };
    let floating = page
        .as_ref()
        .map(|(window, _)| window.starts_with("floating-"));
    // SAFETY: reads the DPI of a live window.
    let scale = f64::from(unsafe { GetDpiForWindow(hwnd) }) / 96.0;
    tracing::info!(
        pane = %pane,
        floating = ?floating,
        scale,
        a = ?flip.a,
        b = ?flip.b,
        page_a = ?flip.page_a,
        page_b = ?flip.page_b,
        "[pane-flip] a browser pane's window is flipping between two places"
    );
}

/// Pane wrapper `hwnd` is destroyed.
#[cfg(target_os = "windows")]
pub(crate) fn window_gone(hwnd: *mut std::ffi::c_void) {
    FLIPS.lock().forget(hwnd as isize);
}

#[cfg(test)]
mod tests {
    use super::*;

    const A: PlacedRect = (6, 41, 748, 800);
    const B: PlacedRect = (6, 41, 748, 798);

    fn ms(t0: Instant, n: u64) -> Instant {
        t0 + Duration::from_millis(n)
    }

    /// Places window 1 at each rect, `step` ms apart from `start`, and returns what was reported.
    fn run(
        flips: &mut Flips,
        t0: Instant,
        start: u64,
        step: u64,
        rects: &[PlacedRect],
    ) -> Vec<Flip> {
        rects
            .iter()
            .enumerate()
            .filter_map(|(i, r)| flips.placed(1, *r, None, ms(t0, start + step * i as u64)))
            .collect()
    }

    #[test]
    fn a_size_that_flips_is_reported_once() {
        let got = run(
            &mut Flips::default(),
            Instant::now(),
            0,
            16,
            &[A, B, A, B, A, B, A, B],
        );
        assert_eq!(
            got,
            vec![Flip {
                a: B,
                b: A,
                page_a: None,
                page_b: None
            }]
        );
    }

    #[test]
    fn a_position_that_flips_is_reported() {
        let down = (6, 43, 748, 800);
        let got = run(
            &mut Flips::default(),
            Instant::now(),
            0,
            16,
            &[A, down, A, down],
        );
        assert_eq!(
            got,
            vec![Flip {
                a: down,
                b: A,
                page_a: None,
                page_b: None
            }]
        );
    }

    #[test]
    fn it_takes_two_places_twice_each() {
        let c = (6, 41, 748, 796);
        for rects in [&[A, B, A][..], &[A, B, A, c], &[A, B, c, B], &[A, A, A, A]] {
            assert!(
                run(&mut Flips::default(), Instant::now(), 0, 16, rects).is_empty(),
                "{rects:?}"
            );
        }
    }

    #[test]
    fn a_drag_resize_stays_quiet() {
        let mut rects: Vec<PlacedRect> = (0..60).map(|i| (6, 41, 748 + i, 800 + i / 2)).collect();
        // Dragged back the way it came.
        let back: Vec<PlacedRect> = rects.iter().rev().skip(1).copied().collect();
        rects.extend(back);
        assert!(run(&mut Flips::default(), Instant::now(), 0, 16, &rects).is_empty());
    }

    #[test]
    fn a_move_and_a_size_message_for_one_change_count_once() {
        let got = run(
            &mut Flips::default(),
            Instant::now(),
            0,
            16,
            &[A, A, B, B, A, A],
        );
        assert!(got.is_empty(), "three places are not a flip: {got:?}");
    }

    #[test]
    fn going_back_and_forth_slowly_stays_quiet() {
        assert!(run(
            &mut Flips::default(),
            Instant::now(),
            0,
            600,
            &[A, B, A, B, A, B]
        )
        .is_empty());
    }

    #[test]
    fn a_pane_is_reported_at_most_once_a_minute() {
        let t0 = Instant::now();
        let mut flips = Flips::default();
        assert_eq!(run(&mut flips, t0, 0, 16, &[A, B, A, B]).len(), 1);
        assert!(run(&mut flips, t0, 30_000, 16, &[A, B, A, B, A, B]).is_empty());
        assert_eq!(run(&mut flips, t0, 61_000, 16, &[A, B, A, B]).len(), 1);
    }

    #[test]
    fn hiding_and_showing_a_pane_is_not_a_flip() {
        let hidden = (0, 0, 0, 0);
        let parked = (-32_768, 41, 748, 800);
        for away in [hidden, parked] {
            let got = run(
                &mut Flips::default(),
                Instant::now(),
                0,
                16,
                &[A, away, A, away, A, away, A],
            );
            assert!(got.is_empty(), "{away:?}: {got:?}");
        }
    }

    #[test]
    fn each_pane_is_followed_on_its_own_and_a_closed_one_is_forgotten() {
        let t0 = Instant::now();
        let mut flips = Flips::default();
        for (i, rect) in [A, B, A].into_iter().enumerate() {
            assert!(flips.placed(1, rect, None, ms(t0, i as u64)).is_none());
            assert!(flips.placed(2, rect, None, ms(t0, i as u64)).is_none());
        }
        flips.forget(2);
        assert!(flips.placed(1, B, None, ms(t0, 10)).is_some());
        assert!(
            flips.placed(2, B, None, ms(t0, 10)).is_none(),
            "a new window starts over"
        );
    }

    #[test]
    fn the_report_carries_the_page_s_rect_at_each_place() {
        let t0 = Instant::now();
        let mut flips = Flips::default();
        let mut got = None;
        for (i, rect) in [A, B, A, B].into_iter().enumerate() {
            got = flips.placed(1, rect, Some(rect), ms(t0, i as u64));
        }
        assert_eq!(
            got,
            Some(Flip {
                a: B,
                b: A,
                page_a: Some(B),
                page_b: Some(A)
            })
        );
    }
}
