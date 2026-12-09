// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Where a pane's window really is, against where it was told to be (Windows child-window panes).
//!
//! A pane is placed by `SetWindowPos` / `DeferWindowPos` and nothing read it back: a pane that landed anywhere else
//! (a placement another thread overwrote, a window that was resized under it) stayed there, drawn over whatever
//! was beside it, until the next rect came. Now each placement is checked at once, put right if it missed, and the
//! miss is logged (`[browser-bounds]`) with what placed it.

#[cfg(any(target_os = "windows", test))]
use cef::Rect;

/// The most a placed pane's window may differ from the rect it was told, on any edge, and still count as placed
/// (the rounding of a fractional display scale).
#[cfg(any(target_os = "windows", test))]
const PLACED_TOLERANCE_PX: i32 = 1;

/// The range a child window's position can take: Windows keeps it in 16 bits, so a pane parked far off screen
/// (the page of a hidden tab is sent to x = -100000) is placed at the edge of the range instead.
#[cfg(any(target_os = "windows", test))]
const WINDOW_COORD_RANGE: std::ops::RangeInclusive<i32> = -32768..=32767;

/// `want` as the system can place it: the position held to `WINDOW_COORD_RANGE`, the size as it was.
#[cfg(any(target_os = "windows", test))]
fn reachable(want: &Rect) -> Rect {
    let hold = |v: i32| v.clamp(*WINDOW_COORD_RANGE.start(), *WINDOW_COORD_RANGE.end());
    Rect {
        x: hold(want.x),
        y: hold(want.y),
        width: want.width,
        height: want.height,
    }
}

/// Whether `got`, where a pane's window really is, is the rect it was told (`want`) within `PLACED_TOLERANCE_PX`,
/// a rect beyond what a window can take counting as told when the window sits at the nearest it can.
#[cfg(any(target_os = "windows", test))]
fn placed_as_told(got: &Rect, want: &Rect) -> bool {
    let edges = |r: &Rect| [r.x, r.y, r.x + r.width, r.y + r.height];
    edges(got)
        .iter()
        .zip(edges(&reachable(want)))
        .all(|(g, w)| (g - w).abs() <= PLACED_TOLERANCE_PX)
}

/// How many times a pane's window was found somewhere other than where it was told, since the host started.
#[cfg(target_os = "windows")]
static BOUNDS_CORRECTIONS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// Read pane wrapper `wrapper`'s rect back (parent coordinates) after it was placed at `want`. A wrapper anywhere
/// else is put at `want` again at once and the miss is logged with `cause` (`[browser-bounds]`), so a pane that
/// strays shows in the log and for no longer than one placement. Returns whether it was already in place.
#[cfg(target_os = "windows")]
pub(crate) fn verify_placed(wrapper: isize, want: &Rect, cause: &str) -> bool {
    use windows_sys::Win32::Foundation::{POINT, RECT};
    use windows_sys::Win32::Graphics::Gdi::MapWindowPoints;
    use windows_sys::Win32::UI::WindowsAndMessaging::{GetParent, GetWindowRect};

    let hwnd = wrapper as *mut std::ffi::c_void;
    let mut r = RECT {
        left: 0,
        top: 0,
        right: 0,
        bottom: 0,
    };
    let parent = unsafe { GetParent(hwnd) };
    if unsafe { GetWindowRect(hwnd, &mut r) } == 0 {
        return true;
    }
    if !parent.is_null() {
        unsafe {
            MapWindowPoints(
                std::ptr::null_mut(),
                parent,
                &mut r as *mut RECT as *mut POINT,
                2,
            )
        };
    }
    let got = Rect {
        x: r.left,
        y: r.top,
        width: r.right - r.left,
        height: r.bottom - r.top,
    };
    if placed_as_told(&got, want) {
        return true;
    }
    let corrections = BOUNDS_CORRECTIONS.fetch_add(1, std::sync::atomic::Ordering::Relaxed) + 1;
    tracing::warn!(
        cause,
        corrections,
        want = ?(want.x, want.y, want.width, want.height),
        got = ?(got.x, got.y, got.width, got.height),
        "[browser-bounds] a pane was not where it was told: put back"
    );
    crate::browser_pane::wrapper::resize_wrapper(hwnd, want);
    false
}

/// Place pane wrapper `wrapper` at `rect` cut to its parent's client area, and check it landed there. The one way
/// a pane is placed on its own, outside a window's batch (`BrowserPaneManager::resize`).
#[cfg(target_os = "windows")]
pub(crate) fn place_clipped(wrapper: isize, rect: &Rect, cause: &str) {
    use windows_sys::Win32::UI::WindowsAndMessaging::GetParent;

    let parent = unsafe { GetParent(wrapper as *mut std::ffi::c_void) } as isize;
    let to = match super::bounds::client_size(parent) {
        Some(client) if rect.width > 0 && rect.height > 0 => {
            super::bounds::clip_to_client(rect, client)
        }
        _ => Rect {
            x: rect.x,
            y: rect.y,
            width: rect.width,
            height: rect.height,
        },
    };
    if (to.x, to.y, to.width, to.height) != (rect.x, rect.y, rect.width, rect.height) {
        tracing::debug!(cause, "[browser-bounds] cut to the window");
    }
    crate::browser_pane::wrapper::resize_wrapper(wrapper as *mut std::ffi::c_void, &to);
    verify_placed(wrapper, &to, cause);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::browser_panes::bounds::clip_to_client;

    #[test]
    fn a_pane_is_placed_when_each_edge_is_within_a_pixel_of_the_rect_it_was_told() {
        let want = Rect {
            x: 100,
            y: 50,
            width: 400,
            height: 300,
        };
        assert!(placed_as_told(
            &Rect {
                x: 100,
                y: 50,
                width: 400,
                height: 300
            },
            &want
        ));
        assert!(placed_as_told(
            &Rect {
                x: 101,
                y: 49,
                width: 399,
                height: 301
            },
            &want
        ));
        assert!(
            !placed_as_told(
                &Rect {
                    x: 103,
                    y: 50,
                    width: 400,
                    height: 300
                },
                &want
            ),
            "left edge 3 px off"
        );
        assert!(
            !placed_as_told(
                &Rect {
                    x: 100,
                    y: 50,
                    width: 400,
                    height: 330
                },
                &want
            ),
            "bottom edge 30 px off"
        );
        assert!(
            !placed_as_told(
                &Rect {
                    x: 0,
                    y: 0,
                    width: 0,
                    height: 0
                },
                &want
            ),
            "a pane at the origin, empty"
        );
    }

    #[test]
    fn a_pane_parked_far_off_screen_is_placed_when_it_sits_at_the_edge_of_what_a_window_can_take() {
        // The page of a hidden tab is sent to x = -100000; the system places it at -32768, still off screen. That is
        // where it was told to be as far as it can go, not a miss to put back on every park.
        let parked = Rect {
            x: -100_000,
            y: 0,
            width: 749,
            height: 971,
        };
        let at_the_edge = Rect {
            x: -32_768,
            y: 0,
            width: 749,
            height: 971,
        };
        assert!(placed_as_told(&at_the_edge, &parked));
        assert!(
            !placed_as_told(
                &Rect {
                    x: 0,
                    y: 0,
                    width: 749,
                    height: 971
                },
                &parked
            ),
            "a parked pane found on screen is a miss"
        );
        assert!(
            !placed_as_told(
                &Rect {
                    x: -32_768,
                    y: 0,
                    width: 700,
                    height: 971
                },
                &parked
            ),
            "the size still has to be as told"
        );
    }

    #[test]
    fn a_rect_inside_the_range_is_left_as_it_is() {
        let r = Rect {
            x: -20,
            y: 7,
            width: 300,
            height: 200,
        };
        let held = reachable(&r);
        assert_eq!((held.x, held.y, held.width, held.height), (-20, 7, 300, 200));
        let far = reachable(&Rect {
            x: 90_000,
            y: -90_000,
            width: 10,
            height: 10,
        });
        assert_eq!((far.x, far.y), (32_767, -32_768));
    }

    #[test]
    fn whatever_rect_a_pane_is_given_it_is_placed_inside_the_window() {
        // The guard for every event that moves a pane: the rect that reaches the wrapper is inside the client
        // area, whether it is the page's own, held at its last rect or stretched.
        let client = (960, 800);
        let rects = [
            Rect {
                x: 500,
                y: 100,
                width: 500,
                height: 300,
            },
            Rect {
                x: -20,
                y: -10,
                width: 300,
                height: 200,
            },
            Rect {
                x: 900,
                y: 700,
                width: 400,
                height: 400,
            },
            Rect {
                x: 2000,
                y: 2000,
                width: 50,
                height: 50,
            },
            Rect {
                x: 0,
                y: 0,
                width: 5000,
                height: 5000,
            },
        ];
        for r in rects {
            let c = clip_to_client(&r, client);
            assert!(
                c.x >= 0 && c.y >= 0 && c.x + c.width <= client.0 && c.y + c.height <= client.1,
                "{:?}",
                (c.x, c.y, c.width, c.height)
            );
        }
    }
}
