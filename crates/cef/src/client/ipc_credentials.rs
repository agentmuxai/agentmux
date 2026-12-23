// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Handing the host's IPC credentials to the frontend's pages.
//!
//! The window's address carries no token: the host puts the port and token into
//! the page's globals itself, as the page starts loading (`on_load_start`, so
//! they are there before the app's scripts need them, for a browser already
//! registered as an app window) and when the load ends (`on_load_end`, for any
//! page that began before its browser was registered). Only the frontend's own pages get them (see
//! `app_navigation::injects_ipc_credentials`).

use crate::browser_pane::identity::address_for_log;
use cef::*;

use super::AgentMuxHandler;
use crate::state::BrowserKind;

/// Whether the credentials may go in as a page starts loading: only for a browser
/// registered as one of the app's own windows. A browser not registered yet might be
/// a browser pane (registration can trail the first navigation), so it waits for
/// `on_load_end`, which has always been the first hook to inject.
pub(super) fn may_inject_at_start(kind: Option<&BrowserKind>) -> bool {
    matches!(kind, Some(BrowserKind::TopLevel { .. } | BrowserKind::Floater { .. }))
}

/// The script that sets the page's host globals: the IPC port and token, and whether the page carries the window
/// opacity itself (`page_fade`), which the Opacity menu reads to say if menus are solid at low opacity (#48092). The
/// address cannot say it: only the main window's carries a hint, and native Wayland is alpha-capable whatever the setting.
fn credentials_js(ipc_port: impl std::fmt::Display, ipc_token: &str, page_fade: bool) -> String {
    format!(
        "window.__AGENTMUX_IPC_PORT__ = {ipc_port}; window.__AGENTMUX_IPC_TOKEN__ = '{ipc_token}'; \
         window.__AGENTMUX_PAGE_FADE__ = {page_fade};"
    )
}

impl AgentMuxHandler {
    /// Injects `window.__AGENTMUX_IPC_PORT__` / `__AGENTMUX_IPC_TOKEN__` into the
    /// browser's main frame when it shows the frontend. `at_start`: called as the
    /// page starts loading, where an unregistered browser gets nothing yet.
    pub(crate) fn inject_ipc_credentials(&self, browser: &Browser, at_start: bool) {
        if at_start && !may_inject_at_start(self.registered_kind(browser).as_ref()) {
            return;
        }
        // Re-inject the host IPC creds on EVERY main-frame load of OUR OWN
        // frontend — crucially INCLUDING `is_browser_pane` floating-pane /
        // pool windows, which host our frontend (on our localhost origin)
        // but were starved of creds by the old `!is_browser_pane` gate.
        //
        // Why every load, not just the first: the frontend strips
        // `ipc_port`/`ipc_token` from the URL after reading them once
        // (cef-init.ts token-leak fix), so any reload (Vite HMR, WebGL
        // context-loss reload, or the bridge auto-recover itself) arrives
        // cred-less. Without re-injection, `setupCefApi` can't rebuild
        // `window.api` → the permanent "window.api still undefined after 5s"
        // blank + ~5s reload storm observed on floating-pool windows (#52).
        //
        // Gate on frame ORIGIN, not the pane flag: inject only when the
        // loading main frame is on our frontend origin. A real browser pane
        // rendering a remote site (example.com) is a different origin and
        // still never receives the bearer token — preserving exactly the
        // leak protection the `is_browser_pane` gate was meant to provide.
        let Some(frame) = browser.main_frame() else { return };
        let frame_url = CefString::from(&frame.url()).to_string();
        // Authoritative port (self.ipc_port is 0 for floating-pane/pool
        // handlers — see resolved_ipc_port). Injecting 0 would make the
        // frontend's invokeCommand reject the creds and time out on
        // get_backend_endpoints (#52).
        let ipc_port = self.resolved_ipc_port();
        // Only the frontend's own pages get the creds, in every window: an
        // app window that somehow loaded another site, or a browser pane on a
        // remote one, gets nothing (app_navigation.rs).
        // A browser pane gets none, even when it is showing the frontend's address: that is
        // decided from what the browser is registered as. A browser not registered yet falls
        // back to the origin alone, as before; a pane is registered when it is created.
        let registered_as_pane = super::pane_frontend_guard::shows_web_pages(self.registered_kind(browser).as_ref());
        let origins = self.frontend_origins();
        let should_inject = super::app_navigation::injects_ipc_credentials(&frame_url, &origins, registered_as_pane);
        if registered_as_pane && super::app_navigation::is_frontend_address(&frame_url, &origins) {
            tracing::warn!("a browser pane is showing the app's own address: it gets no IPC credentials");
        }
        if should_inject {
            let ipc_token = &self.state.ipc_token;
            let js = credentials_js(ipc_port, ipc_token, crate::app::window_settings::page_carries_fade());
            let code = CefString::from(js.as_str());
            let empty = CefString::from("");
            frame.execute_java_script(Some(&code), Some(&empty), 0);
            tracing::info!(
                "Injected IPC port {} into page ({}): {}",
                ipc_port,
                if at_start { "load start" } else { "load end" },
                address_for_log("", &frame_url)
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_credentials_script_says_whether_the_page_carries_the_window_opacity() {
        assert_eq!(
            credentials_js(4321, "tok", true),
            "window.__AGENTMUX_IPC_PORT__ = 4321; window.__AGENTMUX_IPC_TOKEN__ = 'tok'; window.__AGENTMUX_PAGE_FADE__ = true;"
        );
        assert!(credentials_js(1, "t", false).ends_with("window.__AGENTMUX_PAGE_FADE__ = false;"));
    }

    #[test]
    fn only_a_registered_app_window_gets_the_credentials_as_the_page_starts() {
        assert!(may_inject_at_start(Some(&BrowserKind::TopLevel { is_pool: false })));
        assert!(may_inject_at_start(Some(&BrowserKind::TopLevel { is_pool: true })));
        assert!(may_inject_at_start(Some(&BrowserKind::Floater { is_pool: false })));
        assert!(may_inject_at_start(Some(&BrowserKind::Floater { is_pool: true })));
    }

    #[test]
    fn a_pane_a_popup_and_a_browser_not_registered_yet_wait_for_the_load_to_end() {
        assert!(!may_inject_at_start(Some(&BrowserKind::Pane { block_id: "b".into() })));
        assert!(!may_inject_at_start(Some(&BrowserKind::Popup)));
        assert!(!may_inject_at_start(None));
    }
}
