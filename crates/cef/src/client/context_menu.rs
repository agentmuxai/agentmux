// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! `ContextMenuHandler` body for browser panes — suppresses CEF's native
//! Chrome-style right-click menu (Back/Forward/Reload/Print/View Page
//! Source/Inspect) and hands control to the frontend's own unified pane
//! context menu instead. See
//! docs/specs/SPEC_BROWSER_PANE_UNIFIED_CONTEXT_MENU_2026_08_15.md.
//!
//! Main-app windows never install this handler at all (see
//! `client::handlers::AgentMuxClient::context_menu_handler`, gated on
//! `is_browser_pane`) — the main app's own right-click menu is handled
//! entirely in DOM via `app.tsx`'s `onContextMenu={showTextInputContextMenu}`,
//! which already works because the main app IS its own DOM content, unlike a
//! browser pane's native overlay.

use cef::*;

use super::AgentMuxHandler;

/// Whether CEF's own menu may open for a right-click no frontend menu answers. Not with dev mode off (its menu has an
/// Inspect item), and never in a test build that runs off-screen (`AGENTMUX_TEST_OFFSCREEN`): there the native menu
/// opens where nobody can see or dismiss it, and on macOS it runs a modal loop on the UI thread, so the whole host
/// stops answering until the process is killed.
pub(crate) fn native_menu_allowed(dev_mode_on: bool, offscreen: bool) -> bool {
    dev_mode_on && !offscreen
}

/// Whether a window gets a context-menu handler at all: a browser pane always (its menu is the frontend's), any other
/// window only in an off-screen test build, to keep the native menu from opening there ([`native_menu_allowed`]).
pub(crate) fn installs_handler(is_browser_pane: bool, offscreen: bool) -> bool {
    is_browser_pane || offscreen
}

/// The answer when no frontend menu will show for this right-click. CEF's own
/// menu has an Inspect item, so with dev mode off the click shows no menu at
/// all instead (0 = let CEF show its menu, 1 = handled).
fn native_menu_unless_it_inspects(cb: &mut RunContextMenuCallback) -> ::std::os::raw::c_int {
    if native_menu_allowed(crate::dev_mode::dev_mode_on(), agentmux_common::test_offscreen::active()) {
        return 0;
    }
    cb.cancel();
    1
}

/// The handler of a window that is not a browser pane, in an off-screen test build: no native menu, ever. (A real
/// window never gets it: its right-click is the page's own, as before.)
pub(crate) fn no_native_menu(callback: Option<&mut RunContextMenuCallback>) -> ::std::os::raw::c_int {
    match callback {
        Some(cb) => {
            cb.cancel();
            1
        }
        None => 0,
    }
}

impl AgentMuxHandler {
    /// Runs on CEF's `run_context_menu`. Suppresses CEF's native menu for a
    /// browser pane — returns 1 (handled) and calls `callback.cancel()` —
    /// ONLY when `browser-pane-context-menu` was actually routed somewhere a
    /// listener can hear it. When `block_id`/`params` can't be resolved, OR
    /// the pane's owning window can't be determined, falls through to CEF's
    /// own native menu (return 0) instead: suppressing unconditionally in
    /// that case would show NO menu at all (reagentx P1 on PR #2599) — worse
    /// than Chromium's native one. Except with dev mode off: CEF's menu has an
    /// Inspect item, so then that click shows no menu (`native_menu_unless_it_inspects`).
    ///
    /// `cancel()`, never `cont()`: `cont()` tells CEF a specific native menu
    /// command was chosen (by id) and to execute it — we're not running any
    /// CEF-native command through this path at all. The frontend's menu
    /// items (Back/Forward/Reload/Print/View Source/Inspect/split/replace/
    /// color/close) each invoke their own existing IPC command directly
    /// (`browser_pane_go_back`, `browser_pane_print`, etc.) once the user
    /// clicks one — entirely independent of this callback.
    pub(crate) fn run_context_menu(
        &mut self,
        browser: Option<&mut Browser>,
        frame: Option<&mut Frame>,
        params: Option<&mut ContextMenuParams>,
        callback: Option<&mut RunContextMenuCallback>,
    ) -> ::std::os::raw::c_int {
        let Some(cb) = callback else { return 0 };
        let Some(b) = browser.as_deref() else { return native_menu_unless_it_inspects(cb) };
        let Some(block_id) = crate::browser_pane::callbacks::resolve_pane_block_id(&self.state, b) else {
            return native_menu_unless_it_inspects(cb);
        };
        let Some(p) = params else { return native_menu_unless_it_inspects(cb) };

        // Route to the pane's ACTUAL owning window, not just "main" — a pane
        // torn off into its own floating window has its own JS context, and
        // `blockframe.tsx`'s listener there is what needs this event. Same
        // fix already applied to `browser-pane-shortcut` (codex P2 on
        // #2548) — see that call site for the identical pattern.
        let Some(window_label) = self.state.browser_pane_window_label(&block_id) else {
            tracing::warn!(
                "[browser-pane-context-menu] no owning window label for block_id={}, falling back to CEF's native menu",
                block_id
            );
            return native_menu_unless_it_inspects(cb);
        };

        // Stash the ACTUAL frame that was right-clicked (not necessarily
        // `browser.main_frame()` — a page with sub-frames/iframes, e.g. ads
        // or embeds, can have the selection/focus live in one of those
        // instead) so the Copy/Cut/Paste menu items act on the right frame
        // when the user clicks one, rather than always the top-level frame
        // regardless of where the right-click actually landed (reagentx P1
        // on PR #2599). Print/View Source/Inspect/Reload/Back/Forward stay
        // top-level-only — CEF's own equivalents for those are Browser-level
        // (or, for View Source, an accepted simplification — see
        // `browser_panes::navigation::view_source`'s doc comment).
        if let Some(f) = frame.as_deref() {
            self.state
                .browser_pane_context_menu_frame
                .lock()
                .insert(block_id.clone(), f.clone());
        }

        // Coordinates are relative to the PANE's own render view origin, not
        // the main window — the frontend translates them using the pane's
        // own `.browser-placeholder` rect (the inner content element the
        // native overlay is positioned to exactly match — NOT the outer
        // `.block-<block_id>` wrapper, which also contains the header/title
        // bar/nav bar above it; using that offset the menu downward by the
        // header chrome's height, reagentx P1 on an earlier PR #2599 pass).
        // See the `browser-pane-context-menu` listener in `blockframe.tsx`.
        let x = p.xcoord();
        let y = p.ycoord();
        let link_url = CefString::from(&p.link_url()).to_string();
        // The picture under the click, for "Save image as…": only a real image (a video or a plain
        // element has a source of its own that is not a picture to keep).
        let image_url = if p.media_type() == ContextMenuMediaType::IMAGE { CefString::from(&p.source_url()).to_string() } else { String::new() };
        let page_url = CefString::from(&p.page_url()).to_string();
        let selection_text = CefString::from(&p.selection_text()).to_string();
        let is_editable = p.is_editable() != 0;

        let b_owned = b.clone();
        let can_go_back = b_owned.can_go_back() != 0;
        let can_go_forward = b_owned.can_go_forward() != 0;

        let delivered = crate::events::emit_event_to_window(
            &self.state,
            &window_label,
            "browser-pane-context-menu",
            &serde_json::json!({
                "block_id": block_id,
                "x": x,
                "y": y,
                "link_url": link_url,
                "image_url": image_url,
                "page_url": page_url,
                "selection_text": selection_text,
                "is_editable": is_editable,
                "can_go_back": can_go_back,
                "can_go_forward": can_go_forward,
            }),
        );
        if !delivered {
            return native_menu_unless_it_inspects(cb);
        }

        cb.cancel();
        1
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_native_menu_never_opens_in_an_offscreen_test_build() {
        // Where a person can see and close it, it opens only with dev mode on (it has Inspect), as before.
        assert!(native_menu_allowed(true, false));
        assert!(!native_menu_allowed(false, false));
        // Off-screen nobody can close it, and on macOS it blocks the UI thread: never, dev mode or not.
        assert!(!native_menu_allowed(true, true));
        assert!(!native_menu_allowed(false, true));
    }

    #[test]
    fn only_a_browser_pane_or_an_offscreen_test_build_gets_a_context_menu_handler() {
        assert!(installs_handler(true, false), "a browser pane's menu is the frontend's, as before");
        assert!(installs_handler(true, true));
        assert!(!installs_handler(false, false), "a real main window keeps its own DOM right-click, untouched");
        assert!(installs_handler(false, true), "an off-screen test window cancels the native menu");
    }

    #[test]
    fn a_window_without_a_callback_is_left_alone() {
        assert_eq!(no_native_menu(None), 0);
    }
}
