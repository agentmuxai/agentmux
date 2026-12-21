// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Hide a floating window that is closing, at once: the layout save, the view teardown and the srv calls of the close come
//! after it. (Windows hides the HWND directly; this is the Views windows of macOS and Linux.)

use std::sync::Arc;

use cef::*;

use super::get_window_on_ui;
use crate::state::AppState;

wrap_task! {
    pub struct HideWindowTask {
        state: Arc<AppState>,
        label: String,
    }

    impl Task {
        fn execute(&self) {
            if let Some(window) = get_window_on_ui(&self.state, &self.label) {
                window.hide();
            }
        }
    }
}

pub fn post_hide_window(state: &Arc<AppState>, label: &str) {
    let mut task = HideWindowTask::new(state.clone(), label.to_string());
    post_task(ThreadId::UI, Some(&mut task));
}
