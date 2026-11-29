// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! A popup window a browser pane's page opened was registered: what the host does about it.

use std::collections::VecDeque;
use std::sync::Arc;

use cef::*;

use crate::state::AppState;

/// `browser` was registered as `label`. Remember which pane opened it and tell srv, which records which agent (if
/// any) may drive it (SPEC_BROWSER_PANE_NATIVE_POPUPS_AGENT_DRIVEN_2026_10_08.md §4); and give its page the brands a
/// pane's has.
pub(super) fn note_created(state: &Arc<AppState>, openers: &mut VecDeque<(Option<String>, String)>, browser: &Browser, label: &str) {
    if let Some((Some(opener), url)) = openers.pop_front() {
        state.popup_openers.lock().insert(label.to_string(), opener.clone());
        super::lifecycle::report_popup_window(state, "opened", label, &opener, &url);
    }
    crate::browser_pane::client_hints::install_labelled(state, browser.identifier(), label.to_string());
}
