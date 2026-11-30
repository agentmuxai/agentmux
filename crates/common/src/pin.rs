// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! A pane pinned to its window: it stays on screen, on one edge of the window's content area, in every window tab
//! (`docs/specs/SPEC_PIN_PANE_TO_WINDOW_2026_11_23.md`). The workspace holds the list; the pane's block lives in the
//! workspace's hidden pin shelf tab, so it keeps a tab like every other block.

use serde::{Deserialize, Serialize};

/// Most panes pinned to one window.
pub const MAX_PINS: usize = 3;
/// Most panes pinned to one edge.
pub const MAX_PINS_PER_EDGE: usize = 2;
/// The most of the content area the pinned bands take along one axis: the left and right bands together, the top and
/// bottom bands together.
pub const MAX_PIN_AXIS_FRACTION: f64 = 0.5;
/// The thickness a pin gets when the caller names none, as a fraction of the content area.
pub const DEFAULT_PIN_SIZE: f64 = 0.3;
/// The thinnest a pinned band is: a fraction of the content area.
pub const MIN_PIN_SIZE: f64 = 0.1;

/// The edge of the content area a pinned pane's band sits on.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PinEdge {
    Left,
    Right,
    Top,
    Bottom,
}

impl PinEdge {
    /// `left` and `right` bands are columns (thickness is width); `top` and `bottom` are rows.
    pub fn is_horizontal_axis(self) -> bool {
        matches!(self, Self::Left | Self::Right)
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "left" => Some(Self::Left),
            "right" => Some(Self::Right),
            "top" => Some(Self::Top),
            "bottom" => Some(Self::Bottom),
            _ => None,
        }
    }
}

/// One pinned pane: where it sits and how thick its band is.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PinRecord {
    #[serde(rename = "blockid")]
    pub block_id: String,
    pub edge: PinEdge,
    /// The band's thickness as a fraction (0..1) of the window's content area along the axis it crosses, so a window
    /// resize keeps the proportion.
    pub size: f64,
    /// The order of the pins on one edge, outermost first.
    pub order: u32,
}

/// The thickness of `edge`'s band: its thickest pin (the pins on an edge share one band).
pub fn band_size(pins: &[PinRecord], edge: PinEdge) -> f64 {
    pins.iter().filter(|p| p.edge == edge).map(|p| p.size).fold(0.0, f64::max)
}

/// Why `pin` cannot be added to `pins`, or `None` when it can: the limits of spec section 5.2.
pub fn refuse_pin(pins: &[PinRecord], pin: &PinRecord) -> Option<&'static str> {
    if pins.iter().any(|p| p.block_id == pin.block_id) {
        return Some("that pane is already pinned");
    }
    if pins.len() >= MAX_PINS {
        return Some("No room to pin here: unpin another pane first.");
    }
    if pins.iter().filter(|p| p.edge == pin.edge).count() >= MAX_PINS_PER_EDGE {
        return Some("No room to pin here: unpin another pane first.");
    }
    let mut next = pins.to_vec();
    next.push(pin.clone());
    axis_over_limit(&next)
}

/// `Some(reason)` when the bands of `pins` take more than half of the content area along an axis.
pub fn axis_over_limit(pins: &[PinRecord]) -> Option<&'static str> {
    let across = band_size(pins, PinEdge::Left) + band_size(pins, PinEdge::Right);
    let down = band_size(pins, PinEdge::Top) + band_size(pins, PinEdge::Bottom);
    // A hair of slack so two bands of 0.25 are not refused by float rounding.
    if across > MAX_PIN_AXIS_FRACTION + 1e-9 || down > MAX_PIN_AXIS_FRACTION + 1e-9 {
        return Some("No room to pin here: unpin another pane first.");
    }
    None
}

/// A thickness inside the allowed range (a NaN becomes the default).
pub fn clamp_size(size: f64) -> f64 {
    if size.is_nan() {
        return DEFAULT_PIN_SIZE;
    }
    size.clamp(MIN_PIN_SIZE, MAX_PIN_AXIS_FRACTION)
}

/// The next `order` on `edge`.
pub fn next_order(pins: &[PinRecord], edge: PinEdge) -> u32 {
    pins.iter().filter(|p| p.edge == edge).map(|p| p.order + 1).max().unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pin(id: &str, edge: PinEdge, size: f64) -> PinRecord {
        PinRecord { block_id: id.into(), edge, size, order: 0 }
    }

    #[test]
    fn three_pins_at_most_and_two_on_an_edge() {
        let mut pins = vec![pin("a", PinEdge::Left, 0.2), pin("b", PinEdge::Left, 0.2)];
        assert!(refuse_pin(&pins, &pin("c", PinEdge::Left, 0.2)).is_some(), "a third on one edge");
        assert!(refuse_pin(&pins, &pin("c", PinEdge::Top, 0.2)).is_none());
        pins.push(pin("c", PinEdge::Top, 0.2));
        assert!(refuse_pin(&pins, &pin("d", PinEdge::Bottom, 0.1)).is_some(), "a fourth pin");
    }

    #[test]
    fn the_bands_take_at_most_half_of_an_axis() {
        let pins = vec![pin("a", PinEdge::Left, 0.3)];
        assert!(refuse_pin(&pins, &pin("b", PinEdge::Right, 0.25)).is_some(), "0.3 + 0.25 is over half");
        assert!(refuse_pin(&pins, &pin("b", PinEdge::Right, 0.2)).is_none());
        // The top band is another axis.
        assert!(refuse_pin(&pins, &pin("b", PinEdge::Top, 0.5)).is_none());
    }

    #[test]
    fn two_pins_on_one_edge_share_one_band() {
        let pins = vec![pin("a", PinEdge::Left, 0.2), pin("b", PinEdge::Left, 0.3)];
        assert_eq!(band_size(&pins, PinEdge::Left), 0.3);
        assert_eq!(band_size(&pins, PinEdge::Right), 0.0);
    }

    #[test]
    fn a_pane_is_pinned_once() {
        assert!(refuse_pin(&[pin("a", PinEdge::Left, 0.2)], &pin("a", PinEdge::Top, 0.2)).is_some());
    }

    #[test]
    fn sizes_are_clamped_and_orders_follow_the_edge() {
        assert_eq!(clamp_size(f64::NAN), DEFAULT_PIN_SIZE);
        assert_eq!(clamp_size(0.0), MIN_PIN_SIZE);
        assert_eq!(clamp_size(0.9), MAX_PIN_AXIS_FRACTION);
        let pins = vec![PinRecord { order: 1, ..pin("a", PinEdge::Left, 0.2) }];
        assert_eq!(next_order(&pins, PinEdge::Left), 2);
        assert_eq!(next_order(&pins, PinEdge::Top), 0);
    }
}
