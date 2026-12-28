// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! macOS: which AgentMux window a person sees at a point, out of the window server's list of every window on screen.

use std::collections::HashMap;

/// One entry of the window server's list.
#[derive(Clone, Copy)]
pub(super) struct ScreenWindow {
    pub(super) number: i64,
    pub(super) layer: i64,
    pub(super) x: f64,
    pub(super) y: f64,
    pub(super) width: f64,
    pub(super) height: f64,
}

/// From here up a window belongs to the system's own furniture (`kCGDockWindowLevel`): the Dock, Notification Center,
/// the menu bar, a drag's picture, the cursor. The Dock's and Notification Center's cover the whole screen, clear
/// where nothing is drawn, so what lies under them is what the person sees.
const SYSTEM_LAYER: i64 = 20;

/// The label of the AgentMux window a person sees at the point, out of `windows` from front to back. A window of any
/// other app in front of it hides it, so the search stops there; so does the drag's own source window.
pub(super) fn label_at(
    windows: impl Iterator<Item = ScreenWindow>,
    labels: &HashMap<i64, String>,
    source: &str,
    x: f64,
    y: f64,
) -> Option<String> {
    windows
        .filter(|w| x >= w.x && x <= w.x + w.width && y >= w.y && y <= w.y + w.height)
        .find(|w| w.layer < SYSTEM_LAYER || labels.contains_key(&w.number))
        .and_then(|w| labels.get(&w.number))
        .filter(|label| *label != source)
        .cloned()
}

#[cfg(test)]
mod tests {
    use super::*;

    const SCREEN: (f64, f64, f64, f64) = (0.0, 0.0, 1710.0, 1112.0);
    const LEFT: (f64, f64, f64, f64) = (0.0, 100.0, 800.0, 600.0);
    const RIGHT: (f64, f64, f64, f64) = (850.0, 100.0, 800.0, 600.0);

    fn window(number: i64, layer: i64, (x, y, width, height): (f64, f64, f64, f64)) -> ScreenWindow {
        ScreenWindow {
            number,
            layer,
            x,
            y,
            width,
            height,
        }
    }

    /// What lies in front of every app's windows on macOS 26: the cursor, the menu bar, Notification Center, the Dock.
    fn system() -> Vec<ScreenWindow> {
        vec![
            window(900, 2147483630, (880.0, 100.0, 41.0, 59.0)),
            window(901, 24, (0.0, 0.0, 1710.0, 39.0)),
            window(902, 21, SCREEN),
            window(903, 20, SCREEN),
        ]
    }

    /// The label under (900, 120), a point on the strip of the window on the right, with `apps` behind the system's.
    fn over_right(apps: &[ScreenWindow]) -> Option<String> {
        let labels = HashMap::from([(1, "main".to_string()), (2, "window-2".to_string())]);
        label_at(
            system().into_iter().chain(apps.iter().copied()),
            &labels,
            "main",
            900.0,
            120.0,
        )
    }

    #[test]
    fn the_systems_full_screen_windows_hide_nothing() {
        assert_eq!(
            over_right(&[window(1, 0, LEFT), window(2, 0, RIGHT)]).as_deref(),
            Some("window-2")
        );
    }

    #[test]
    fn another_apps_window_in_front_blocks_the_join() {
        assert_eq!(over_right(&[window(50, 0, RIGHT), window(2, 0, RIGHT)]), None);
        // Also one that floats above normal windows, as a panel or a picture-in-picture does.
        assert_eq!(over_right(&[window(51, 3, RIGHT), window(2, 0, RIGHT)]), None);
    }

    #[test]
    fn another_apps_window_behind_or_beside_blocks_nothing() {
        let apps = [window(50, 0, LEFT), window(2, 0, RIGHT), window(51, 0, SCREEN)];
        assert_eq!(over_right(&apps).as_deref(), Some("window-2"));
    }

    #[test]
    fn the_source_window_in_front_keeps_its_tab() {
        assert_eq!(over_right(&[window(1, 0, SCREEN), window(2, 0, RIGHT)]), None);
    }

    #[test]
    fn empty_screen_is_nobodys() {
        assert_eq!(over_right(&[window(1, 0, LEFT), window(60, -2147483603, SCREEN)]), None);
    }
}
