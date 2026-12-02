// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! A pane pinned to its window: it stays on screen, at the place it has in its own tab, in every window tab
//! (`docs/specs/SPEC_PIN_TRANSFORM_FACILITY_2026_12_02.md` §9). A pin is a flag: the pane's block stays in its tab
//! and in that tab's layout, so pinning and unpinning in that tab change no layout at all. Where the pane sits is
//! read from that layout, the one place its size is kept; the workspace holds only the list of pinned blocks.

use serde::{Deserialize, Serialize};

/// Most panes pinned to one window. One: a pinned pane is drawn over the other tabs' panes, and two would have to be
/// kept from covering each other.
pub const MAX_PINS: usize = 1;

/// The refusal a pin past `MAX_PINS` gets.
pub const REFUSE_FULL: &str = "One pane is pinned to a window at a time: unpin the pinned pane first.";
/// The refusal the only pane of a tab gets: drawn over the other tabs it would cover each of them whole.
pub const REFUSE_ALONE: &str = "The only pane of a tab cannot be pinned: it would cover every other tab.";
/// The refusal a maximized pane gets: a pinned pane is drawn at its place in the layout, which a maximized pane is not at.
pub const REFUSE_MAXIMIZED: &str = "A maximized pane cannot be pinned: restore it first.";

/// One pinned pane.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PinRecord {
    /// The block the pin is on: one tab of the pane (a pane with several tabs is pinned whole, through this one).
    #[serde(rename = "blockid")]
    pub block_id: String,
    /// The order the pins were made in, first is 0.
    pub order: u32,
}

/// Why `block_id` cannot be added to `pins`, or `None` when it can.
pub fn refuse_pin(pins: &[PinRecord], block_id: &str) -> Option<&'static str> {
    if pins.iter().any(|p| p.block_id == block_id) {
        return Some("that pane is already pinned");
    }
    if pins.len() >= MAX_PINS {
        return Some(REFUSE_FULL);
    }
    None
}

/// The next `order`.
pub fn next_order(pins: &[PinRecord]) -> u32 {
    pins.iter().map(|p| p.order + 1).max().unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pin(id: &str, order: u32) -> PinRecord {
        PinRecord { block_id: id.into(), order }
    }

    #[test]
    fn one_pin_at_most_and_a_pane_is_pinned_once() {
        assert!(refuse_pin(&[], "a").is_none());
        assert_eq!(refuse_pin(&[pin("a", 0)], "b"), Some(REFUSE_FULL));
        assert_eq!(refuse_pin(&[pin("a", 0)], "a"), Some("that pane is already pinned"));
    }

    #[test]
    fn orders_count_up() {
        assert_eq!(next_order(&[]), 0);
        assert_eq!(next_order(&[pin("a", 3)]), 4);
    }

    #[test]
    fn a_pin_stored_with_an_edge_and_a_size_still_reads() {
        // The fields of the pin band this replaced are ignored.
        let old = r#"{"blockid":"a","edge":"left","size":0.3,"order":2}"#;
        assert_eq!(serde_json::from_str::<PinRecord>(old).unwrap(), pin("a", 2));
    }
}
