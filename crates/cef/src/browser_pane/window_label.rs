// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! What a host label says its browser was made as: the main window, a
//! window, a window of the warm window pool, a floating pane, one of the warm
//! pane pool, or a browser pane.
//!
//! The label's text is asked "is this a pool window", "is this a window" in
//! many places, each with its own `starts_with`. They ask here, so the
//! prefixes are written once and an overlap between them (`window-pool-` is
//! also `window-`, `floating-pool-` is also `floating-`) is decided once.
//! It sits beside `label.rs`, which does the same for a browser pane's label.
//!
//! A label does not change when a pool window is promoted: `window-pool-…`
//! names a window made in the pool, not one still in it. Whether it is still
//! in the pool is a fact of the host state (`is_unpromoted_pool_label`,
//! `is_unpromoted_pane_pool_label`) and of its `BrowserKind`, never of the
//! text.

use super::label::is_pane_label;

const WINDOW: &str = "window-";
const WINDOW_POOL: &str = "window-pool-";
const FLOATING: &str = "floating-";
const FLOATING_POOL: &str = "floating-pool-";

/// The form of a host label.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum LabelForm {
    /// `main`.
    Main,
    /// `window-<id>`, made as a window.
    Window,
    /// `window-pool-<id>`, made in the warm window pool.
    WindowPool,
    /// `floating-<id>`, made as a floating pane.
    Floating,
    /// `floating-pool-<id>`, made in the warm pane pool.
    FloatingPool,
    /// `browser-pane-<block>-<seq>`.
    Pane,
    /// Anything else (a sign-in popup, a label of another kind).
    Other,
}

impl LabelForm {
    /// Made in a warm pool, window or pane: `window-pool-` or `floating-pool-`.
    pub(crate) fn made_in_pool(self) -> bool {
        matches!(self, LabelForm::WindowPool | LabelForm::FloatingPool)
    }

    /// A `window-` label, the pool's included.
    // Asked by the Windows close-routing hook only, so far.
    #[cfg_attr(not(target_os = "windows"), allow(dead_code))]
    pub(crate) fn is_window(self) -> bool {
        matches!(self, LabelForm::Window | LabelForm::WindowPool)
    }
}

/// The form of `label`, from its text alone.
pub(crate) fn classify(label: &str) -> LabelForm {
    // The longer prefix first: a pool label also starts with the plain one.
    if label == "main" {
        LabelForm::Main
    } else if label.starts_with(WINDOW_POOL) {
        LabelForm::WindowPool
    } else if label.starts_with(WINDOW) {
        LabelForm::Window
    } else if label.starts_with(FLOATING_POOL) {
        LabelForm::FloatingPool
    } else if label.starts_with(FLOATING) {
        LabelForm::Floating
    } else if is_pane_label(label) {
        LabelForm::Pane
    } else {
        LabelForm::Other
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every form a label takes, with what the prefix tests it replaces said of it.
    #[test]
    fn every_label_form_is_classified_as_its_prefix_tests_read_it() {
        // (label, form, starts_with("window-"), starts_with("window-pool-") || starts_with("floating-pool-"))
        let cases: &[(&str, LabelForm, bool, bool)] = &[
            ("main", LabelForm::Main, false, false),
            ("window-0f8fad5bd9cb469fa16570867728950e", LabelForm::Window, true, false),
            ("window-3", LabelForm::Window, true, false),
            ("window-pool-0f8fad5bd9cb469fa16570867728950e", LabelForm::WindowPool, true, true),
            ("window-pool-test-1", LabelForm::WindowPool, true, true),
            ("floating-0f8fad5bd9cb469fa16570867728950e", LabelForm::Floating, false, false),
            ("floating-pool-0f8fad5bd9cb469fa16570867728950e", LabelForm::FloatingPool, false, true),
            ("browser-pane-block-1-7", LabelForm::Pane, false, false),
            ("popup-1", LabelForm::Other, false, false),
            ("", LabelForm::Other, false, false),
            // Not a prefix match: no dash after the word.
            ("window", LabelForm::Other, false, false),
            ("floating", LabelForm::Other, false, false),
            ("mainframe", LabelForm::Other, false, false),
        ];
        for &(label, form, is_window, made_in_pool) in cases {
            assert_eq!(classify(label), form, "{label:?}");
            assert_eq!(classify(label).is_window(), is_window, "{label:?} is_window");
            assert_eq!(classify(label).made_in_pool(), made_in_pool, "{label:?} made_in_pool");
            // The two readings are the prefix tests they stand for, on every label.
            assert_eq!(classify(label).is_window(), label.starts_with("window-"), "{label:?}");
            assert_eq!(
                classify(label).made_in_pool(),
                label.starts_with("window-pool-") || label.starts_with("floating-pool-"),
                "{label:?}"
            );
        }
    }

    #[test]
    fn a_promoted_pool_window_keeps_its_form() {
        // Promotion changes the host's state, never the label: the form says
        // where the window was made, so nothing here may be read as "still in
        // the pool".
        let label = "window-pool-0f8fad5bd9cb469fa16570867728950e";
        assert_eq!(classify(label), LabelForm::WindowPool);
        assert!(classify(label).is_window());
    }
}
