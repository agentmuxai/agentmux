// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Linux and macOS: a window's close waits for the panes closed in it to be gone.
//!
//! A closed Browser pane's overlay is destroyed only once its browser has finished closing
//! (`AppState::pending_overlay_destroy`): a view taken away earlier trips Chromium's
//! `weak_ptr.h` check, which aborts the host and with it every window. Closing the window takes
//! the view away too, so it waits as well, hidden meanwhile.

use std::collections::HashMap;
use std::sync::Arc;

use cef::*;

use super::{get_window_on_ui, CloseWindowTask};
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

/// Whether the close of `window` waits another turn, `looks` turns in. `pending` is the closed
/// panes not yet gone, each with the window it was in.
fn waits<T>(pending: &HashMap<String, (String, T)>, window: &str, looks: u32) -> bool {
    looks < MAX_LOOKS && pending.values().any(|(of, _)| of == window)
}

wrap_task! {
    struct CloseAfterPanesTask {
        state: Arc<AppState>,
        label: String,
        looks: u32,
    }

    impl Task {
        fn execute(&self) {
            // The lock is dropped here: hiding or closing a window can run callbacks that take it.
            let wait = waits(&self.state.pending_overlay_destroy.lock(), &self.label, self.looks);
            if !wait {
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
    use super::{waits, MAX_LOOKS};
    use std::collections::HashMap;

    fn pending(panes: &[(&str, &str)]) -> HashMap<String, (String, ())> {
        panes.iter().map(|(pane, window)| (pane.to_string(), (window.to_string(), ()))).collect()
    }

    #[test]
    fn a_window_waits_for_a_pane_closed_in_it_and_no_other() {
        let panes = pending(&[("browser-pane-a-1", "floating-1")]);
        assert!(waits(&panes, "floating-1", 0));
        assert!(!waits(&panes, "floating-2", 0));
        assert!(!waits(&panes, "main", 0));
        assert!(!waits(&pending(&[]), "floating-1", 0));
    }

    #[test]
    fn a_pane_that_never_finishes_closing_does_not_keep_its_window() {
        let panes = pending(&[("browser-pane-a-1", "floating-1")]);
        assert!(waits(&panes, "floating-1", MAX_LOOKS - 1));
        assert!(!waits(&panes, "floating-1", MAX_LOOKS));
    }
}
