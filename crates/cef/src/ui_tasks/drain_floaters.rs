// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! A floating pane goes with the last main window (invariant FP-LIFE).

use std::sync::Arc;

use crate::state::AppState;

/// The floating panes a person sees: torn off, or taken from the warm pane pool and renamed `floating-*`. The warm ones
/// (`floating-pool-*`) are closed with the rest of the pools.
fn live_floaters(labels: impl IntoIterator<Item = String>) -> Vec<String> {
    labels.into_iter().filter(|l| l.starts_with("floating-") && !l.starts_with("floating-pool-")).collect()
}

/// Called when the drain begins. On macOS and Linux nothing else ends a floating pane: the message loop waits for its
/// browser, so AgentMux kept running with only the pane on screen. Windows quits the loop itself once no main window is
/// left. With "Keep running" on there is no drain, and the pane stays.
pub(super) fn close_floaters(state: &Arc<AppState>) {
    if cfg!(target_os = "windows") {
        return;
    }
    for label in live_floaters(state.top_level_labels()) {
        super::post_close_window(state, &label);
    }
}

#[cfg(test)]
mod tests {
    use super::live_floaters;

    #[test]
    fn the_drain_closes_the_floating_panes_a_person_sees() {
        let labels = ["main", "window-pool-1", "window-2", "floating-pool-3", "floating-4", "browser-pane-5-1"];
        assert_eq!(live_floaters(labels.map(String::from)), ["floating-4"]);
    }

    /// The drain's pool sweep passes a promoted floater by, so the cascade has to ask for this too.
    #[test]
    fn the_drain_cascade_closes_the_floating_panes() {
        let src = include_str!("window.rs");
        let cascade = &src[src.find("pub(crate) fn begin_drain_and_cascade(").expect("the cascade")..];
        let cascade = &cascade[..cascade.find("\n}").expect("its end")];
        assert!(cascade.contains("drain_floaters::close_floaters(state)"));
    }
}
