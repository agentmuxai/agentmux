// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// Keep the person's focus when an agent's floating pane opens
// (docs/specs/SPEC_AGENT_PANE_PLACEMENT_FLOATING_2026_11_22.md §2.4, §8).
//
// CEF Views' `Window::show()` activates the window, and the CEF Views API has no show-inactive call. On Linux (X11, or
// XWayland) the window manager then gives the new window the foreground and the window the person was typing in loses
// it. The spec's fallback is to hand the foreground back right after the new window is mapped: this reads the active
// window (`_NET_ACTIVE_WINDOW` of the root) before the show and, when the floater has become the active one a moment
// later, asks the window manager (the same EWMH client message a pager sends) to activate the previous window again.
// It may flicker for a frame. macOS and native Wayland are not handled here: nothing is changed on them.

#[cfg(target_os = "linux")]
use cef::*;

/// The X window to hand the foreground back to, when showing `floater` took it: the one that was active before the
/// show, if it is not the floater, and the floater is the active window now. `None` leaves things as they are (the
/// foreground did not move, or there is nowhere to give it back to).
pub(crate) fn window_to_return_to(previous: Option<u32>, now: Option<u32>, floater: u32) -> Option<u32> {
    let previous = previous.filter(|p| *p != floater && *p != 0)?;
    (now == Some(floater)).then_some(previous)
}

/// The active window before a floater is shown, to give back to (`None` where this is not done).
#[cfg(target_os = "linux")]
pub(crate) fn before_show() -> Option<u32> {
    x11::active_window()
}

#[cfg(not(target_os = "linux"))]
pub(crate) fn before_show() -> Option<u32> {
    None
}

/// After a floater is shown without the person asking for it: hand the foreground back to `previous` if the show took
/// it. Checked a few times, since the window manager gives it a moment after the window is mapped.
#[cfg(target_os = "linux")]
pub(crate) fn after_show(window: &cef::Window, previous: Option<u32>) {
    let floater = window.window_handle() as u32;
    if previous.is_none() || floater == 0 {
        return;
    }
    // One flag for the three checks: once the foreground went back, a later check must not take it from a floater the
    // person has since chosen.
    let handed_back = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    for delay_ms in [40, 200, 600] {
        let mut task = ReturnFocusTask::new(previous, floater, handed_back.clone());
        post_delayed_task(ThreadId::UI, Some(&mut task), delay_ms);
    }
}

#[cfg(not(target_os = "linux"))]
pub(crate) fn after_show(_window: &cef::Window, _previous: Option<u32>) {}

#[cfg(target_os = "linux")]
wrap_task! {
    struct ReturnFocusTask {
        previous: Option<u32>,
        floater: u32,
        handed_back: std::sync::Arc<std::sync::atomic::AtomicBool>,
    }

    impl Task {
        fn execute(&self) {
            if self.handed_back.load(std::sync::atomic::Ordering::SeqCst) {
                return;
            }
            let Some(back) = window_to_return_to(self.previous, x11::active_window(), self.floater) else {
                return;
            };
            match x11::activate(back) {
                Ok(()) => {
                    self.handed_back.store(true, std::sync::atomic::Ordering::SeqCst);
                    tracing::info!(target: "pool:pane", back, floater = self.floater, "[floater] handed the foreground back after an agent's floating pane opened");
                }
                Err(e) => tracing::warn!(target: "pool:pane", "[floater] could not hand the foreground back: {e}"),
            }
        }
    }
}

#[cfg(target_os = "linux")]
mod x11 {
    use std::error::Error;

    use x11rb::connection::Connection;
    use x11rb::protocol::xproto::{AtomEnum, ClientMessageEvent, ConnectionExt as _, EventMask};
    use x11rb::rust_connection::RustConnection;

    fn atom(conn: &RustConnection, name: &[u8]) -> Result<u32, Box<dyn Error>> {
        Ok(conn.intern_atom(false, name)?.reply()?.atom)
    }

    /// The window the window manager says is active (`_NET_ACTIVE_WINDOW` on the root), if it names one.
    pub(super) fn active_window() -> Option<u32> {
        let (conn, screen) = x11rb::connect(None).ok()?;
        let root = conn.setup().roots.get(screen)?.root;
        let prop = atom(&conn, b"_NET_ACTIVE_WINDOW").ok()?;
        let reply = conn.get_property(false, root, prop, AtomEnum::WINDOW, 0, 1).ok()?.reply().ok()?;
        let first = reply.value32()?.next();
        first.filter(|w| *w != 0)
    }

    /// Ask the window manager to activate `window`: the `_NET_ACTIVE_WINDOW` client message to the root, from a
    /// pager (source 2), with no timestamp.
    pub(super) fn activate(window: u32) -> Result<(), Box<dyn Error>> {
        let (conn, screen) = x11rb::connect(None)?;
        let root = conn.setup().roots.get(screen).ok_or("no X screen")?.root;
        let prop = atom(&conn, b"_NET_ACTIVE_WINDOW")?;
        let event = ClientMessageEvent::new(32, window, prop, [2u32, 0, 0, 0, 0]);
        conn.send_event(false, root, EventMask::SUBSTRUCTURE_REDIRECT | EventMask::SUBSTRUCTURE_NOTIFY, event)?;
        conn.flush()?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::window_to_return_to;

    #[test]
    fn the_foreground_goes_back_when_the_floater_took_it() {
        assert_eq!(window_to_return_to(Some(10), Some(77), 77), Some(10));
    }

    #[test]
    fn nothing_moves_when_the_foreground_did_not_move_or_there_is_nowhere_to_go() {
        // The person already clicked elsewhere, or the manager gave it to a third window: not the floater's doing.
        assert_eq!(window_to_return_to(Some(10), Some(10), 77), None);
        assert_eq!(window_to_return_to(Some(10), Some(55), 77), None);
        assert_eq!(window_to_return_to(Some(10), None, 77), None);
        // No window was active before, or it was the floater itself, or a null id.
        assert_eq!(window_to_return_to(None, Some(77), 77), None);
        assert_eq!(window_to_return_to(Some(77), Some(77), 77), None);
        assert_eq!(window_to_return_to(Some(0), Some(77), 77), None);
    }
}
