// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Floating panes an agent opened, which the focus hook does not let take the foreground until the person clicks or
//! raises one.

/// Whether an activated window counts as one the person can see. A floating pane an agent opened does not until the
/// person clicks it: the activation it gets while its browser is created was asked for by nobody.
pub(super) fn counts_as_seen(visible: bool, unasked: bool, by_click: bool) -> bool {
    visible && (by_click || !unasked)
}

/// Cold floating panes an agent opened, with when: see `counts_as_seen`.
#[cfg(target_os = "windows")]
static UNASKED: std::sync::LazyLock<std::sync::Mutex<std::collections::HashMap<usize, std::time::Instant>>> =
    std::sync::LazyLock::new(Default::default);

/// How long after it is created such a floater's own activation is handed back: its page asks for focus again about a
/// second after it first loads.
#[cfg(target_os = "windows")]
const UNASKED_FOR: std::time::Duration = std::time::Duration::from_secs(5);

/// `hwnd` is a floating pane being created that must not take the foreground.
#[cfg(target_os = "windows")]
pub(crate) fn note_unasked(hwnd: *mut std::ffi::c_void) {
    if let Ok(mut map) = UNASKED.lock() {
        map.retain(|_, since| since.elapsed() < UNASKED_FOR);
        map.insert(hwnd as usize, std::time::Instant::now());
    }
}

#[cfg(target_os = "windows")]
pub(super) fn is_unasked(hwnd: *mut std::ffi::c_void) -> bool {
    UNASKED.lock().is_ok_and(|map| map.get(&(hwnd as usize)).is_some_and(|since| since.elapsed() < UNASKED_FOR))
}

/// The person clicked it, or raised it from AgentMux (`focus_on_ui`): it is theirs from now on.
#[cfg(target_os = "windows")]
pub(crate) fn asked_for(hwnd: *mut std::ffi::c_void) {
    if let Ok(mut map) = UNASKED.lock() {
        map.remove(&(hwnd as usize));
    }
}

#[cfg(test)]
mod tests {
    use super::counts_as_seen;

    #[test]
    fn an_agents_floater_takes_the_foreground_only_when_the_person_clicks_it() {
        assert!(!counts_as_seen(true, true, false), "its own activation while it is created is handed back");
        assert!(counts_as_seen(true, true, true));
        assert!(counts_as_seen(true, false, false), "any other window the person can see keeps it");
        assert!(!counts_as_seen(false, false, true));
    }
}
