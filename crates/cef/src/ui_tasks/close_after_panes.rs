// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Linux and macOS: a window's close waits for the panes closed in it to be gone.
//!
//! A closed Browser pane's overlay is destroyed only once its browser has finished closing
//! (`AppState::pending_overlay_destroy`): a view taken away earlier trips Chromium's
//! `weak_ptr.h` check, which aborts the host and with it every window. Closing the window takes
//! the view away too, so it waits as well, hidden meanwhile.
//!
//! A floating window goes with its panes, and the pane's own close can arrive just after the
//! window's. So a pane still open in a floating window is closed here first, and waited for too.

use std::collections::HashMap;
use std::sync::Arc;

use cef::*;

use super::{get_window_on_ui, CloseWindowTask};
use crate::browser_pane::label::pane_block_id;
use crate::state::AppState;

const LOOK_EVERY_MS: i64 = 50;

/// After this many looks (5 s) the window closes anyway: a pane that never finishes closing must
/// not leave a hidden window behind.
const MAX_LOOKS: u32 = 100;

/// Close window `label`, on the UI thread, once no pane closed in it is still on its way out.
pub(super) fn close_when_panes_are_gone(state: &Arc<AppState>, label: &str) {
    let mut task = CloseAfterPanesTask::new(state.clone(), label.to_string(), 0);
    post_task(ThreadId::UI, Some(&mut task));
}

/// Whether one of `panes` (pane to its window and overlay) is in `window`.
fn holds<T>(panes: &HashMap<String, (String, T)>, window: &str) -> bool {
    panes.values().any(|(of, _)| of == window)
}

/// Whether the close of `window` waits another turn, `looks` turns in: it holds a pane closed and
/// not yet gone (`closing`), or it is a floating window with a pane still open in it (`open`).
fn waits(closing: bool, open: bool, window: &str, looks: u32) -> bool {
    looks < MAX_LOOKS && (closing || (open && window.starts_with("floating-")))
}

/// Close the panes still open in floating window `window`, the way any pane is closed.
fn close_open_panes(state: &Arc<AppState>, window: &str) {
    if !window.starts_with("floating-") {
        return;
    }
    let open: Vec<String> = {
        let overlays = state.browser_pane_overlays.lock();
        overlays.iter().filter(|(_, (of, _))| of == window).map(|(pane, _)| pane.clone()).collect()
    };
    for pane in open {
        let Some(block_id) = pane_block_id(&pane) else { continue };
        // Not the pane already made again elsewhere under the same block (a dock or tear-off).
        if state.live_browser_pane_label(block_id).as_deref() == Some(pane.as_str()) {
            state.browser_panes.close(block_id, state);
        }
    }
}

wrap_task! {
    struct CloseAfterPanesTask {
        state: Arc<AppState>,
        label: String,
        looks: u32,
    }

    impl Task {
        fn execute(&self) {
            if self.looks == 0 {
                close_open_panes(&self.state, &self.label);
            }
            // Each lock is dropped here: hiding or closing a window can run callbacks that take it.
            let closing = holds(&self.state.pending_overlay_destroy.lock(), &self.label);
            let open = holds(&self.state.browser_pane_overlays.lock(), &self.label);
            if !waits(closing, open, &self.label, self.looks) {
                if self.looks >= MAX_LOOKS {
                    tracing::warn!(label = %self.label, "[close-window] a closed pane is still not gone: closing the window anyway");
                }
                let mut close = CloseWindowTask::new(self.state.clone(), self.label.clone());
                post_task(ThreadId::UI, Some(&mut close));
                return;
            }
            if self.looks == 0 {
                tracing::info!(label = %self.label, "[close-window] waiting for the window's closed panes to be gone");
                if let Some(window) = get_window_on_ui(&self.state, &self.label) {
                    window.hide();
                }
            }
            let mut next = CloseAfterPanesTask::new(self.state.clone(), self.label.clone(), self.looks + 1);
            post_delayed_task(ThreadId::UI, Some(&mut next), LOOK_EVERY_MS);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{holds, waits, MAX_LOOKS};
    use std::collections::HashMap;

    fn panes(of: &[(&str, &str)]) -> HashMap<String, (String, ())> {
        of.iter().map(|(pane, window)| (pane.to_string(), (window.to_string(), ()))).collect()
    }

    #[test]
    fn a_window_holds_its_own_panes_and_no_others() {
        let closing = panes(&[("browser-pane-a-1", "floating-1")]);
        assert!(holds(&closing, "floating-1"));
        assert!(!holds(&closing, "floating-2"));
        assert!(!holds(&closing, "main"));
        assert!(!holds(&panes(&[]), "floating-1"));
    }

    #[test]
    fn a_window_waits_for_a_closed_pane_and_a_floating_one_for_an_open_pane_too() {
        assert!(waits(true, false, "main", 0));
        assert!(waits(true, false, "floating-1", 0));
        assert!(waits(false, true, "floating-1", 0));
        // Another window's open panes are not this close's to end.
        assert!(!waits(false, true, "main", 0));
        assert!(!waits(false, false, "floating-1", 0));
    }

    #[test]
    fn a_pane_that_never_finishes_closing_does_not_keep_its_window() {
        assert!(waits(true, false, "floating-1", MAX_LOOKS - 1));
        assert!(!waits(true, false, "floating-1", MAX_LOOKS));
    }
}
