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
use std::sync::atomic::{AtomicU32, Ordering};
#[cfg(target_os = "linux")]
use std::sync::Arc;

#[allow(unused_imports)]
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

/// Labels of cold-path floaters (the pane pool was empty, so the window is created and shown later by the reveal path)
/// that an agent opened without the person asking for them.
#[cfg(target_os = "linux")]
static COLD_INACTIVE: std::sync::Mutex<Vec<String>> = std::sync::Mutex::new(Vec::new());

/// Remember that the cold-path floater `label` must not take the foreground when its reveal shows it (`activate` is
/// false: an agent opened it).
pub(crate) fn note_cold_inactive(label: &str, activate: Option<bool>) {
    #[cfg(target_os = "linux")]
    if activate == Some(false) {
        COLD_INACTIVE.lock().unwrap_or_else(|e| e.into_inner()).push(label.to_string());
    }
    #[cfg(not(target_os = "linux"))]
    let _ = (label, activate);
}

/// Show `window` (the reveal path), handing the foreground back after it when `label` was noted as one that must not
/// take it. Every other window is shown as before.
pub(crate) fn show_window(label: &str, window: &cef::Window) {
    #[cfg(target_os = "linux")]
    let keep = {
        let mut cold = COLD_INACTIVE.lock().unwrap_or_else(|e| e.into_inner());
        cold.iter().position(|l| l == label).map(|i| cold.remove(i)).is_some()
    };
    #[cfg(not(target_os = "linux"))]
    let keep = {
        let _ = label;
        false
    };
    let previous = if keep { before_show() } else { None };
    window.show();
    if keep {
        after_show(window, previous);
    }
}

/// After a floater is shown without the person asking for it: hand the foreground back if the show took it. The window
/// manager gives it a moment after the window is mapped, and the page's own focus requests (the pane created inside
/// the floater, its first load) can take it again about a second later, so the foreground is watched for a few
/// seconds (see `GUARD_TICKS`).
#[cfg(target_os = "linux")]
pub(crate) fn after_show(window: &cef::Window, previous: Option<u32>) {
    let floater = window.window_handle() as u32;
    let Some(previous) = previous.filter(|_| floater != 0) else {
        return;
    };
    let guard = Guard { other: Arc::new(AtomicU32::new(previous)), handed: Arc::new(AtomicU32::new(0)) };
    post_tick(floater, guard, GUARD_TICKS, FIRST_TICK_MS);
}

#[cfg(not(target_os = "linux"))]
pub(crate) fn after_show(_window: &cef::Window, _previous: Option<u32>) {}

/// How long the foreground is watched: this many checks, `TICK_MS` apart, the first after `FIRST_TICK_MS`.
#[cfg(target_os = "linux")]
const GUARD_TICKS: u32 = 30;
#[cfg(target_os = "linux")]
const FIRST_TICK_MS: i64 = 40;
#[cfg(target_os = "linux")]
const TICK_MS: i64 = 100;
/// At most this many handbacks per floater, so a person who clicks the new floater (or a window manager that gives it
/// the foreground again) is not fought for the whole watch.
#[cfg(target_os = "linux")]
const MAX_HANDBACKS: u32 = 2;

/// What one floater's watch shares across its checks: the last window that was active and was not the floater (the
/// person's choice, updated as they move), and how many handbacks were made.
#[cfg(target_os = "linux")]
#[derive(Clone)]
struct Guard {
    other: Arc<AtomicU32>,
    handed: Arc<AtomicU32>,
}

#[cfg(target_os = "linux")]
fn post_tick(floater: u32, guard: Guard, left: u32, delay_ms: i64) {
    let mut task = ReturnFocusTask::new(floater, guard, left);
    post_delayed_task(ThreadId::UI, Some(&mut task), delay_ms);
}

#[cfg(target_os = "linux")]
wrap_task! {
    struct ReturnFocusTask {
        floater: u32,
        guard: Guard,
        left: u32,
    }

    impl Task {
        fn execute(&self) {
            let active = x11::active_window();
            if let Some(other) = active.filter(|a| *a != self.floater) {
                self.guard.other.store(other, Ordering::SeqCst);
            }
            let other = Some(self.guard.other.load(Ordering::SeqCst));
            let wanted = window_to_return_to(other, active, self.floater);
            if let Some(back) = wanted.filter(|_| self.guard.handed.load(Ordering::SeqCst) < MAX_HANDBACKS) {
                self.guard.handed.fetch_add(1, Ordering::SeqCst);
                match x11::activate(back) {
                    Ok(()) => tracing::info!(target: "pool:pane", back, floater = self.floater, "[floater] handed the foreground back after an agent's floating pane opened"),
                    Err(e) => tracing::warn!(target: "pool:pane", "[floater] could not hand the foreground back: {e}"),
                }
            }
            if self.left > 1 {
                post_tick(self.floater, self.guard.clone(), self.left - 1, TICK_MS);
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
