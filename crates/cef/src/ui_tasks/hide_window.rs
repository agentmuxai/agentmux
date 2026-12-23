// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Hide a floating window that is closing, at once: the layout save, the view teardown and the srv calls of the close come
//! after it. Or show it again, when that close did not happen. (Windows does both on the HWND directly; this is the Views
//! windows of macOS and Linux.)

use std::sync::Arc;

use cef::*;

use super::get_window_on_ui;
use crate::state::AppState;

wrap_task! {
    pub struct HideWindowTask {
        state: Arc<AppState>,
        label: String,
        shown: bool,
    }

    impl Task {
        fn execute(&self) {
            if let Some(window) = get_window_on_ui(&self.state, &self.label) {
                if self.shown {
                    window.show();
                } else {
                    window.hide();
                }
            }
        }
    }
}

pub fn post_window_shown(state: &Arc<AppState>, label: &str, shown: bool) {
    let mut task = HideWindowTask::new(state.clone(), label.to_string(), shown);
    post_task(ThreadId::UI, Some(&mut task));
}
