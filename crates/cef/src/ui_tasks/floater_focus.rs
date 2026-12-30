// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// Keep the person's focus when an agent's floating pane opens
// (docs/specs/SPEC_AGENT_PANE_PLACEMENT_FLOATING_2026_11_22.md §2.4, §8).
//
// CEF Views' `Window::show()` activates the window, and the CEF Views API has no show-inactive call. On Linux (X11, or
// XWayland) the window manager then gives the new window the foreground and the window the person was typing in loses
// it. The spec's fallback is to hand the foreground back after the new window is mapped: this reads the active window
// (`_NET_ACTIVE_WINDOW` of the root) before the show and, whenever the floater is the active one at a check during the
// next few seconds, asks the window manager (the same EWMH client message a pager sends) to activate the person's
// window again. It may flicker for a frame. Native Wayland is not handled here: nothing is changed on it.
//
// On macOS such a floater is not `show()`n at all: its window is ordered in without becoming key, which leaves the
// keyboard and the app in front where they are (`order_in_without_key`).
//
// On Windows a floater from the warm pool is shown without activating it (`commands/pane_pool.rs`). A cold one is also
// shown that way, but creating the browser inside it can still take the foreground, so the same watch hands it back.
// Windows says when a click activated a window, so a click on the new floater ends its watch at once.

#[cfg(any(target_os = "linux", target_os = "windows"))]
use std::sync::Arc;
use std::sync::Mutex;

#[allow(unused_imports)]
use cef::*;

/// A floater's foreground watch, kept free of the window system so what it decides is tested. It is stepped with the
/// active window at each check.
///
/// A floater taking the foreground is an *episode*: it is handed back to the last window that was active and was not
/// a floater of ours (the person's own choice as they move), and the episode counts once the foreground is seen to
/// have moved. Within one episode the window manager can re-assert the floater for a moment, so a few attempts are
/// allowed before the next sighting; a watch gives up after `MAX_EPISODES`, so a person who clicks the new floater
/// is not fought for the whole watch.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Watch {
    other: u32,
    episodes: u32,
    attempts: u32,
    in_episode: bool,
}

const MAX_EPISODES: u32 = 3;
const MAX_ATTEMPTS: u32 = 4;

impl Watch {
    /// A watch that hands back to `other` (0: nowhere to go) until it sees the person move elsewhere.
    pub(crate) fn new(other: u32) -> Self {
        Self { other, episodes: 0, attempts: 0, in_episode: false }
    }

    /// One check: `active` is the window the manager calls active; `guarded(w)` says `w` is another floater of ours
    /// that is itself watched (its activation is not the person's choice). Returns the window to activate, if any.
    pub(crate) fn step(&mut self, active: Option<u32>, floater: u32, guarded: impl Fn(u32) -> bool) -> Option<u32> {
        let active = active.filter(|a| *a != 0)?;
        if active != floater {
            if self.in_episode {
                self.in_episode = false;
                self.episodes += 1;
                self.attempts = 0;
            }
            if !guarded(active) {
                self.other = active;
            }
            return None;
        }
        if self.other == 0 || self.other == floater || self.episodes >= MAX_EPISODES || self.attempts >= MAX_ATTEMPTS {
            return None;
        }
        self.in_episode = true;
        self.attempts += 1;
        Some(self.other)
    }
}

/// The floaters being watched now, each with the window it would hand back to: so a floater opened while another is
/// still watched hands back to that one's target, and never takes the other floater as the person's window.
#[cfg(any(target_os = "linux", target_os = "windows"))]
static WATCHED: Mutex<Vec<(u32, u32)>> = Mutex::new(Vec::new());

#[cfg(any(target_os = "linux", target_os = "windows"))]
fn watched() -> std::sync::MutexGuard<'static, Vec<(u32, u32)>> {
    WATCHED.lock().unwrap_or_else(|e| e.into_inner())
}

#[cfg(any(target_os = "linux", target_os = "windows"))]
fn is_watched(window: u32) -> bool {
    watched().iter().any(|(f, _)| *f == window)
}

/// A click activated `floater` (Windows): it is the person's now, so nothing more is handed back from it.
#[cfg(target_os = "windows")]
pub(crate) fn person_chose(floater: u32) {
    watched().retain(|(f, _)| *f != floater);
}

/// The active window before a floater is shown, to give back to (`None` where this is not done).
#[cfg(any(target_os = "linux", target_os = "windows"))]
pub(crate) fn before_show() -> Option<u32> {
    desktop::active_window()
}

#[cfg(not(any(target_os = "linux", target_os = "windows")))]
pub(crate) fn before_show() -> Option<u32> {
    None
}

/// Labels of cold-path floaters (the pane pool was empty, so the window is created and shown later by the reveal path)
/// that an agent opened without the person asking for them.
static COLD_INACTIVE: Mutex<Vec<String>> = Mutex::new(Vec::new());

/// Remember that the cold-path floater `label` must not take the foreground when it is shown (`activate` is
/// false: an agent opened it).
pub(crate) fn note_cold_inactive(label: &str, activate: Option<bool>) {
    if activate == Some(false) {
        COLD_INACTIVE.lock().unwrap_or_else(|e| e.into_inner()).push(label.to_string());
    }
}

/// Whether `label` was noted by [`note_cold_inactive`]. Asked once: the note is gone after it.
pub(crate) fn take_cold_inactive(label: &str) -> bool {
    let mut cold = COLD_INACTIVE.lock().unwrap_or_else(|e| e.into_inner());
    cold.iter().position(|l| l == label).map(|i| cold.remove(i)).is_some()
}

/// A cold floater about to be shown (Windows): if an agent opened it, what has the foreground now gets it back.
#[cfg(target_os = "windows")]
pub(crate) fn keep_foreground(label: &str, floater: u32) {
    if take_cold_inactive(label) {
        guard(floater, before_show());
    }
}

/// Show a floater the person did not ask for, leaving them the keyboard.
pub(crate) fn show_unasked(window: &cef::Window) {
    #[cfg(target_os = "macos")]
    if super::order_in_without_key(window.window_handle() as *mut std::ffi::c_void) {
        return;
    }
    let previous = before_show();
    window.show();
    after_show(window, previous);
}

/// Show `window` (the reveal path), as [`show_unasked`] when `label` was noted as one that must not take the keyboard.
/// Every other window is shown as before. Says whether it was one of those.
pub(crate) fn show_window(label: &str, window: &cef::Window) -> bool {
    // Windows shows its cold floaters itself (`floating_pane.rs`), not through here.
    #[cfg(not(target_os = "windows"))]
    let unasked = take_cold_inactive(label);
    #[cfg(target_os = "windows")]
    let unasked = {
        let _ = label;
        false
    };
    if unasked {
        show_unasked(window);
    } else {
        window.show();
    }
    unasked
}

/// After a floater is shown without the person asking for it: hand the foreground back if the show took it. The window
/// manager gives it a moment after the window is mapped, and the page's own focus requests (the pane created inside
/// the floater, its first load) can take it again about a second later, so the foreground is watched for a few
/// seconds (see `GUARD_TICKS`).
#[cfg(target_os = "linux")]
pub(crate) fn after_show(window: &cef::Window, previous: Option<u32>) {
    guard(window.window_handle() as u32, previous);
}

#[cfg(not(target_os = "linux"))]
pub(crate) fn after_show(_window: &cef::Window, _previous: Option<u32>) {}

/// Watch the foreground for `floater` and hand it back to `previous` when the floater took it.
#[cfg(any(target_os = "linux", target_os = "windows"))]
pub(crate) fn guard(floater: u32, previous: Option<u32>) {
    let Some(previous) = previous.filter(|_| floater != 0) else {
        return;
    };
    // Shown while another floater of ours is watched: its target is the person's window, not that floater.
    let other = watched().iter().find(|(f, _)| *f == previous).map_or(previous, |(_, o)| *o);
    watched().push((floater, other));
    post_tick(floater, Arc::new(Mutex::new(Watch::new(other))), GUARD_TICKS, FIRST_TICK_MS);
}

/// How long the foreground is watched: this many checks, `TICK_MS` apart, the first after `FIRST_TICK_MS`.
#[cfg(any(target_os = "linux", target_os = "windows"))]
const GUARD_TICKS: u32 = 30;
#[cfg(any(target_os = "linux", target_os = "windows"))]
const FIRST_TICK_MS: i64 = 40;
#[cfg(any(target_os = "linux", target_os = "windows"))]
const TICK_MS: i64 = 100;

#[cfg(any(target_os = "linux", target_os = "windows"))]
fn post_tick(floater: u32, watch: Arc<Mutex<Watch>>, left: u32, delay_ms: i64) {
    let mut task = ReturnFocusTask::new(floater, watch, left);
    post_delayed_task(ThreadId::UI, Some(&mut task), delay_ms);
}

#[cfg(any(target_os = "linux", target_os = "windows"))]
wrap_task! {
    struct ReturnFocusTask {
        floater: u32,
        watch: Arc<Mutex<Watch>>,
        left: u32,
    }

    impl Task {
        fn execute(&self) {
            // Its watch was ended by a click (`person_chose`).
            if !is_watched(self.floater) {
                return;
            }
            let active = desktop::active_window();
            let (back, other) = {
                let mut watch = self.watch.lock().unwrap_or_else(|e| e.into_inner());
                (watch.step(active, self.floater, is_watched), watch.other)
            };
            if let Some(entry) = watched().iter_mut().find(|(f, _)| *f == self.floater) {
                entry.1 = other;
            }
            if let Some(back) = back {
                match desktop::activate(back) {
                    Ok(()) => tracing::info!(target: "pool:pane", back, floater = self.floater, "[floater] handed the foreground back after an agent's floating pane opened"),
                    Err(e) => tracing::warn!(target: "pool:pane", "[floater] could not hand the foreground back: {e}"),
                }
            }
            if self.left > 1 {
                post_tick(self.floater, self.watch.clone(), self.left - 1, TICK_MS);
            } else {
                watched().retain(|(f, _)| *f != self.floater);
            }
        }
    }
}

#[cfg(target_os = "linux")]
use x11 as desktop;
#[cfg(target_os = "windows")]
use win32 as desktop;

#[cfg(target_os = "windows")]
mod win32 {
    use std::error::Error;

    use windows_sys::Win32::Foundation::HWND;
    use windows_sys::Win32::UI::WindowsAndMessaging::{GetForegroundWindow, IsWindowVisible, SetForegroundWindow};

    /// The foreground window, if it is one on screen: the pane pool's hidden windows are not a place the person is.
    pub(super) fn active_window() -> Option<u32> {
        // SAFETY: no pointers are passed; a null or stale handle is answered as not visible.
        let hwnd = unsafe { GetForegroundWindow() };
        if unsafe { IsWindowVisible(hwnd) } == 0 {
            return None;
        }
        Some(hwnd as usize as u32).filter(|w| *w != 0)
    }

    pub(super) fn activate(window: u32) -> Result<(), Box<dyn Error>> {
        // SAFETY: a stale HWND fails harmlessly. A window handle is 32 bits, sign-extended.
        if unsafe { SetForegroundWindow(window as i32 as isize as HWND) } == 0 {
            return Err("Windows refused".into());
        }
        Ok(())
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
    use super::{Watch, MAX_EPISODES};

    #[test]
    fn only_a_floater_opened_without_the_person_asking_is_noted_and_only_once() {
        super::note_cold_inactive("floating-asked", Some(true));
        super::note_cold_inactive("floating-unsaid", None);
        super::note_cold_inactive("floating-agent", Some(false));
        assert!(!super::take_cold_inactive("floating-asked"));
        assert!(!super::take_cold_inactive("floating-unsaid"));
        assert!(super::take_cold_inactive("floating-agent"));
        assert!(!super::take_cold_inactive("floating-agent"));
    }

    #[cfg(target_os = "windows")]
    #[test]
    fn a_click_ends_the_watch_of_that_floater_only() {
        super::watched().extend([(901, 10), (902, 10)]);
        super::person_chose(901);
        assert!(!super::is_watched(901));
        assert!(super::is_watched(902));
        super::person_chose(902);
    }

    const APP: u32 = 10;
    const FLOATER: u32 = 77;

    fn none_guarded(_: u32) -> bool {
        false
    }

    #[test]
    fn the_foreground_goes_back_when_the_floater_took_it() {
        let mut w = Watch::new(APP);
        assert_eq!(w.step(Some(FLOATER), FLOATER, none_guarded), Some(APP));
    }

    #[test]
    fn a_manager_that_reasserts_the_floater_at_once_does_not_spend_the_episodes() {
        let mut w = Watch::new(APP);
        assert_eq!(w.step(Some(FLOATER), FLOATER, none_guarded), Some(APP));
        // The next check still sees the floater: the same episode, asked again.
        assert_eq!(w.step(Some(FLOATER), FLOATER, none_guarded), Some(APP));
        assert_eq!(w.step(Some(APP), FLOATER, none_guarded), None);
        // The page grabs the foreground a second later: a new episode, handed back.
        assert_eq!(w.step(Some(FLOATER), FLOATER, none_guarded), Some(APP));
    }

    #[test]
    fn a_watch_gives_up_after_its_episodes() {
        let mut w = Watch::new(APP);
        for _ in 0..MAX_EPISODES {
            assert_eq!(w.step(Some(FLOATER), FLOATER, none_guarded), Some(APP));
            assert_eq!(w.step(Some(APP), FLOATER, none_guarded), None);
        }
        assert_eq!(w.step(Some(FLOATER), FLOATER, none_guarded), None);
    }

    #[test]
    fn the_person_moving_to_another_window_changes_where_it_goes_back_to() {
        let mut w = Watch::new(APP);
        assert_eq!(w.step(Some(55), FLOATER, none_guarded), None);
        assert_eq!(w.step(Some(FLOATER), FLOATER, none_guarded), Some(55));
    }

    #[test]
    fn another_watched_floater_is_never_the_persons_window() {
        let mut w = Watch::new(APP);
        assert_eq!(w.step(Some(88), FLOATER, |a| a == 88), None);
        assert_eq!(w.step(Some(FLOATER), FLOATER, |a| a == 88), Some(APP));
    }

    #[test]
    fn nothing_moves_with_nowhere_to_go_or_no_active_window() {
        assert_eq!(Watch::new(0).step(Some(FLOATER), FLOATER, none_guarded), None);
        assert_eq!(Watch::new(FLOATER).step(Some(FLOATER), FLOATER, none_guarded), None);
        assert_eq!(Watch::new(APP).step(None, FLOATER, none_guarded), None);
        assert_eq!(Watch::new(APP).step(Some(0), FLOATER, none_guarded), None);
    }
}
