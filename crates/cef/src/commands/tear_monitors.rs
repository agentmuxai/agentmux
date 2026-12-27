// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// The monitors of one drag: where a torn-off pane's picture stops, what size it has as the pointer crosses, and
// where its window opens (docs/specs/SPEC_PANE_TEAROFF_ACROSS_MONITORS_2026_12_26.md). Pure: a layout is given as
// numbers, so every arrangement is tested without the screens. All places are physical pixels of the desktop,
// which are negative left of or above the primary monitor.

/// Left, top, width, height.
pub(crate) type Area = (i32, i32, i32, i32);

/// The smallest and largest side a picture or a torn-off window is given.
pub(crate) const MIN_DIM: i32 = 100;
pub(crate) const MAX_DIM: i32 = 8_000;

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Screen {
    /// The whole monitor.
    pub bounds: Area,
    /// The part a window may cover (without the taskbar).
    pub work: Area,
    /// 1.0 at 100%.
    pub scale: f64,
}

/// The rectangle around every monitor's work area: a picture stops only there.
pub(crate) fn desktop(screens: &[Screen]) -> Option<Area> {
    let edges = |(left, top, width, height): Area| (left, top, left + width, top + height);
    let (left, top, right, bottom) = screens
        .iter()
        .map(|s| edges(s.work))
        .reduce(|a, b| (a.0.min(b.0), a.1.min(b.1), a.2.max(b.2), a.3.max(b.3)))?;
    Some((left, top, right - left, bottom - top))
}

/// The monitor the pointer is on, or the nearest one.
pub(crate) fn under(screens: &[Screen], pointer: (i32, i32)) -> Option<Screen> {
    // The squared distance from the pointer to a monitor: 0 on it.
    let away = |(left, top, width, height): Area| {
        let outside = |at: i32, from: i32, len: i32| (from - at).max(at - (from + len - 1)).max(0) as i64;
        let (x, y) = (outside(pointer.0, left, width), outside(pointer.1, top, height));
        x * x + y * y
    };
    screens.iter().copied().min_by_key(|s| away(s.bounds))
}

/// A size in DIP, in the physical pixels of a monitor at `scale`.
pub(crate) fn sized(size_dip: (f64, f64), scale: f64) -> (i32, i32) {
    let px = |dip: f64| ((dip * scale).round() as i32).clamp(MIN_DIM, MAX_DIM);
    (px(size_dip.0), px(size_dip.1))
}

/// Where a window of `size_dip` opens on `screen` for a picture left at `at`: there, moved as little as needed to be
/// whole inside the work area.
pub(crate) fn opening_place(screen: &Screen, at: (i32, i32), size_dip: (f64, f64)) -> (i32, i32) {
    let ((w, h), (left, top, width, height)) = (sized(size_dip, screen.scale), screen.work);
    let (x, y, _, _) = crate::commands::window_pool::clamp_rect_within(at.0, at.1, w, h, left, top, width, height);
    (x, y)
}

/// Where the picture was when the pane was let go, for the window that opens there.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Landing {
    /// The picture's top-left.
    pub at: (i32, i32),
    /// The pointer, and the monitor under it: the one the window opens on.
    pub pointer: (i32, i32),
    pub screen: Option<Screen>,
}

impl Landing {
    /// The top-left for a window of `size_dip` (`opening_place`).
    pub fn open_at(&self, size_dip: (f64, f64)) -> (i32, i32) {
        self.screen.map_or(self.at, |screen| opening_place(&screen, self.at, size_dip))
    }
}

#[cfg(test)]
mod tests {
    use super::{desktop, opening_place, sized, under, Screen};
    use crate::commands::live_follow::{offset_within, place_within};

    /// A 1920 by 1080 monitor at 100% with a taskbar below.
    const MAIN: Screen = Screen { bounds: (0, 0, 1920, 1080), work: (0, 0, 1920, 1040), scale: 1.0 };
    /// To its right, larger, at 150%.
    const RIGHT: Screen = Screen { bounds: (1920, 0, 2560, 1440), work: (1920, 0, 2560, 1400), scale: 1.5 };
    /// To its left and higher up: negative coordinates.
    const LEFT: Screen = Screen { bounds: (-2560, -180, 2560, 1440), work: (-2560, -180, 2560, 1400), scale: 1.5 };

    #[test]
    fn with_one_monitor_the_limit_is_its_work_area() {
        assert_eq!(desktop(&[MAIN]), Some(MAIN.work));
        assert_eq!(desktop(&[]), None);
    }

    #[test]
    fn crossing_to_the_next_monitor_moves_the_picture_by_the_pointers_movement() {
        let area = desktop(&[MAIN, RIGHT]).unwrap();
        let (offset, size) = ((100, 20), (600, 400));
        let before = place_within((1850, 500), offset, size, area);
        let after = place_within((2010, 500), offset, size, area);
        assert_eq!((after.0 - before.0, after.1 - before.1), (160, 0));
    }

    #[test]
    fn the_outside_edges_of_the_desktop_still_stop_the_picture() {
        let area = desktop(&[MAIN, LEFT]).unwrap();
        assert_eq!(area, (-2560, -180, 4480, 1400));
        let (offset, size) = ((100, 20), (600, 400));
        assert_eq!(place_within((-9000, -9000), offset, size, area), (-2560, -180));
        assert_eq!(place_within((9000, 9000), offset, size, area), (1320, 820));
    }

    #[test]
    fn the_monitor_is_the_one_under_the_pointer_or_the_nearest() {
        let screens = [MAIN, RIGHT, LEFT];
        assert_eq!(under(&screens, (1919, 500)), Some(MAIN));
        assert_eq!(under(&screens, (1920, 500)), Some(RIGHT));
        assert_eq!(under(&screens, (-1, -100)), Some(LEFT));
        // Below the left monitor's end, where no monitor is.
        assert_eq!(under(&screens, (-600, 1400)), Some(LEFT));
    }

    #[test]
    fn release_takes_the_pointers_monitor_though_the_pictures_corner_is_on_the_other() {
        let pointer = (1950, 500);
        let screen = under(&[MAIN, RIGHT], pointer).unwrap();
        assert_eq!(screen, RIGHT);
        // The picture was left across the two, its corner on the first: it opens whole on the second, moved only
        // as far as it has to.
        assert_eq!(opening_place(&screen, (1700, 480), (400.0, 300.0)), (1920, 480));
        // Already whole inside: left where it was.
        assert_eq!(opening_place(&screen, (2500, 480), (400.0, 300.0)), (2500, 480));
    }

    #[test]
    fn a_pane_larger_than_the_target_monitor_is_fitted_to_it() {
        assert_eq!(opening_place(&MAIN, (500, 300), (3000.0, 2000.0)), (0, 0));
        // Too large only once scaled: 1800 by 900 DIP is 2700 by 1350 at 150%.
        assert_eq!(opening_place(&RIGHT, (2500, 400), (1800.0, 900.0)), (1920, 50));
    }

    #[test]
    fn the_grabbed_spot_stays_under_the_pointer_across_a_change_of_scale() {
        let size_dip = (600.0, 400.0);
        let source = sized(size_dip, MAIN.scale);
        let grab = (100, 20);
        let there = sized(size_dip, RIGHT.scale);
        assert_eq!(there, (900, 600));
        // The same spot of the pane: a sixth across, a twentieth down.
        assert_eq!(offset_within(grab, source, there), (150, 30));
        assert_eq!(offset_within(grab, source, sized(size_dip, MAIN.scale)), grab);
    }
}
