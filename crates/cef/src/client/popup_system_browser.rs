// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! A browser pane's popup handed to the system browser, and which pane a log asks about an address for.

use cef::Browser;

use super::AgentMuxHandler;
use crate::browser_pane::identity::address_for_log;

/// Where a browser pane's popup went before it could open as a pane, and
/// still goes when it can't. `open_url_in_default_browser` only spawns a
/// child process, so it's safe from any thread.
pub(super) fn open_popup_in_system_browser(url: &str, pane: &str) {
    let shown = address_for_log(pane, url);
    match crate::commands::platform::open_url_in_default_browser_as(url, &shown) {
        Ok(()) => tracing::info!(link = %shown, "browser-pane popup opened in the system browser"),
        Err(e) => tracing::warn!(link = %shown, error = %e, "failed to open a browser-pane popup in the system browser"),
    }
}

impl AgentMuxHandler {
    /// The pane whose identity decides what a log may name of an address `browser` is at: its own, or for a popup window
    /// its opener's. Empty when there is none.
    pub(super) fn log_pane_of(&self, browser: Option<&Browser>) -> String {
        browser.and_then(|b| self.opener_pane_of(b)).unwrap_or_default()
    }
}
