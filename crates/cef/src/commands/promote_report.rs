// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! What the launcher is told when a warm pool window becomes a window of the user's. It ignores the close of a window
//! it was never told of and does not count it, so closing the other windows looked like closing the last one.

use std::sync::Arc;

use crate::state::AppState;

/// Takes the front tab-pool window for a promote off Windows and reports it out of the pool. (The Windows promote does
/// both in place.)
#[cfg(not(target_os = "windows"))]
pub(super) fn pop_tab_pool_window(state: &Arc<AppState>) -> Option<String> {
    let dispatch = state.host_dispatch(crate::reducer::HostCommand::PopAndPromoteFrontPoolWindow);
    let label = dispatch.promoted_pool_label?;
    crate::launcher_ipc::report_pool_window_removed(label.clone());
    Some(label)
}

/// The promote (the launcher's pool-respawn saga starts on it), then the open, in the Windows promote's order.
#[cfg(not(target_os = "windows"))]
pub(super) fn report_promoted_window(state: &Arc<AppState>, label: &str) {
    crate::launcher_ipc::report_pool_window_promoted(label.to_string());
    crate::launcher_ipc::report_window_opened(label.to_string(), agentmux_common::ipc::WindowKind::FullInstance, None);
    crate::launcher_ipc::compute_and_report_host_counts(state);
}

/// Takes the front pane-pool window for a promote.
pub(super) fn pop_pane_pool_window(state: &Arc<AppState>) -> Option<String> {
    let dispatch = state.host_dispatch(crate::reducer::HostCommand::PopAndPromoteFrontPanePoolWindow);
    dispatch.promoted_pane_pool_label
}

/// A promoted pool floater is open. A floater made without the pool reports itself when its browser is created
/// (`on_after_created`); a pool one is skipped there, as a warm window nobody sees.
pub(super) fn report_floater_opened(state: &Arc<AppState>, label: &str) {
    let meta = state.window_meta(label);
    crate::launcher_ipc::report_window_opened(
        label.to_string(),
        meta.as_ref().map_or(agentmux_common::ipc::WindowKind::FullInstance, |m| m.kind),
        meta.and_then(|m| m.parent_instance_id),
    );
    crate::launcher_ipc::compute_and_report_host_counts(state);
}

/// The floater's window itself, so the launcher does not give its row another window's handle.
#[cfg(target_os = "windows")]
pub(super) fn report_floater_window(label: &str, hwnd: u64) {
    let class = crate::floating_pane::floater_class_name().to_string();
    crate::launcher_ipc::report_hwnd_opened(hwnd, class, label.to_string(), Some(label.to_string()));
}

/// Read off the source: a promote needs a running CEF, and the macOS and Linux ones do not compile on Windows.
#[cfg(test)]
mod tests {
    /// The text of the item that starts with `head`, to its closing brace in the first column.
    fn item<'a>(src: &'a str, head: &str) -> &'a str {
        let from = &src[src.find(head).unwrap_or_else(|| panic!("{head} not found"))..];
        &from[..from.find("\n}\n").expect("its end")]
    }

    fn at(src: &str, what: &str) -> usize {
        src.find(what).unwrap_or_else(|| panic!("no {what}"))
    }

    /// The part of `function` built off Windows.
    fn off_windows(function: &str) -> &str {
        &function[at(function, "#[cfg(not(target_os = \"windows\"))]")..]
    }

    /// A torn-off tab and a new window from the warm pool (macOS and Linux): out of the pool, then open, before the
    /// pool is refilled. The launcher was told neither, so it ignored their closes and did not count them.
    #[test]
    fn a_pool_window_promoted_off_windows_is_reported_to_the_launcher() {
        let pool = include_str!("window_pool.rs");
        let tear_off = item(pool, "#[cfg(not(target_os = \"windows\"))]\npub fn promote_pool_window(");
        let new_window = item(pool, "pub fn promote_pool_window_for_new_window(");
        for path in [tear_off, &new_window[new_window.rfind("#[cfg(not(target_os = \"windows\"))]").expect("branch")..]] {
            let popped = at(path, "pop_tab_pool_window(state)");
            let alive = at(path, "state.get_browser(&label).is_none()");
            let opened = at(path, "report_promoted_window(state, &label)");
            assert!(popped < alive && alive < opened && opened < at(path, "spawn_pool_window(state);"));
        }
        // This file above its tests: the strings here would count themselves.
        let whole = include_str!("promote_report.rs");
        let own = whole.split("#[cfg(test)]\nmod tests").next().unwrap_or(whole);
        at(item(own, "fn pop_tab_pool_window("), "report_pool_window_removed(");
        let report = item(own, "fn report_promoted_window(");
        assert!(at(report, "report_pool_window_promoted(") < at(report, "report_window_opened("), "the launcher's order");
    }

    /// A floater from the pool is reported open like any other, on every platform, and before anything waits on the
    /// window: the launcher was never told, so it ignored the close and did not count it.
    #[test]
    fn a_promoted_floater_is_reported_open_to_the_launcher() {
        let pane = include_str!("pane_pool.rs");
        let promote = item(pane, "pub fn promote_pane_pool_window(");
        let others = off_windows(promote);
        let windows = &promote[..promote.len() - others.len()];
        for (branch, next) in [(windows, "wait_snapshot_shown("), (others, "post_promote_pane_pool_window(")] {
            let opened = at(branch, "report_floater_opened(state, &");
            assert!(at(branch, "relabel_promoted(state, &label)") < opened && opened < at(branch, next));
        }
    }
}
