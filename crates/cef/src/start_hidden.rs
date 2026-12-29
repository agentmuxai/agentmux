// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Start at login, quietly (`docs/specs/SPEC_START_WITH_OS_2026_09_25.md`
//! §3.3).
//!
//! The launcher sets `AGENTMUX_START_HIDDEN` on the first host it spawns for
//! a login start (`--background`), and only when the tray started, so there is
//! always an icon to reach the app from.
//!
//! The "main" window is still created and loaded exactly as on any start: its
//! frontend restores the session, mounts panes (which is what starts agents)
//! and starts the window pool. Only its first reveal is held. Starting with no
//! window at all was rejected: every one of those depends on "main" existing.
//! The windows that restore brings back are held the same way, so their panes'
//! agents start too and nothing shows.
//!
//! The first request for a window releases the hold and shows what it held
//! instead of opening another one: `open_new_window` (tray "New Window", a
//! relaunch, the macOS Dock) and `focus_window` for a held window (a
//! notification click). While held, the instance is unattended: the hold is reported to the host reducer
//! (`HostCommand::SetStartHiddenHeld`), which moves `background_unattended`
//! and records the period in the WS4 audit log, like a period with every
//! window closed.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, MutexGuard};

use crate::state::AppState;

/// Env var the launcher sets.
pub const ENV: &str = "AGENTMUX_START_HIDDEN";

/// The label of the window every hidden start holds back.
pub const HELD_LABEL: &str = "main";

#[derive(Debug, Clone, PartialEq, Eq)]
enum Hold {
    /// "main" is held, and with it the windows built meanwhile. For each, whether
    /// its first reveal was attempted and skipped (`reveal_skipped` for "main",
    /// the value in `others`): a release must then reveal it; otherwise the load
    /// path still will.
    Held { reveal_skipped: bool, others: BTreeMap<String, bool> },
    Released,
}

/// Hold state. Starts held when the env var was set at process start.
///
/// One lock over both facts (held, and whether a reveal was skipped), not two
/// atomics: the load path (UI thread) and a request (IPC thread) race, and
/// with separate flags a release could decide "the load path will show it"
/// while the load path decided "held, skip it", leaving "main" hidden for
/// good (ReAgent P1 on #3854). Under one lock exactly one side shows it.
#[derive(Debug)]
pub struct StartHidden {
    hold: Mutex<Hold>,
}

impl StartHidden {
    pub fn new(held: bool) -> Self {
        let hold = if held { Hold::Held { reveal_skipped: false, others: BTreeMap::new() } } else { Hold::Released };
        Self { hold: Mutex::new(hold) }
    }

    pub fn from_env() -> Self {
        Self::new(std::env::var_os(ENV).is_some())
    }

    fn lock(&self) -> MutexGuard<'_, Hold> {
        self.hold.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Whether the hold is on: no window has been asked for yet.
    pub fn is_holding(&self) -> bool {
        matches!(*self.lock(), Hold::Held { .. })
    }

    /// Whether `label`'s window is one the hold keeps hidden.
    pub fn holds(&self, label: &str) -> bool {
        match &*self.lock() {
            Hold::Held { others, .. } => label == HELD_LABEL || others.contains_key(label),
            Hold::Released => false,
        }
    }

    /// `label`'s window is about to be built. While the hold is on nobody has
    /// asked for a window, so it is held with "main". No effect afterwards.
    pub fn hold_also(&self, label: &str) {
        if let Hold::Held { others, .. } = &mut *self.lock() {
            others.insert(label.to_string(), false);
        }
    }

    /// [`Self::hold_also`] for a window that may be one of the last run's, reopened because that run ended without a
    /// quit: `reproject_of` is then what it replaces. A window somebody asks for has none, and is not held.
    pub fn hold_if_reopened(&self, label: &str, reproject_of: Option<&str>) {
        if reproject_of.is_some() {
            self.hold_also(label);
        }
    }

    /// Called where a top-level window is about to be shown for the first
    /// time. `Skip::Yes` = do not show it; `first` marks the first skipped
    /// attempt (retries are skipped too), which starts the audit period.
    #[cfg(test)]
    pub fn should_skip_reveal(&self, label: Option<&str>) -> Skip {
        self.should_skip_reveal_then(label, || {})
    }

    /// `should_skip_reveal`, running `on_first_skip` under the hold lock, so
    /// the audit entry it writes cannot be reordered against `release_then`'s.
    fn should_skip_reveal_then(&self, label: Option<&str>, on_first_skip: impl FnOnce()) -> Skip {
        let Some(label) = label else { return Skip::No };
        match &mut *self.lock() {
            Hold::Released => Skip::No,
            Hold::Held { reveal_skipped, .. } if label == HELD_LABEL => {
                let first = !std::mem::replace(reveal_skipped, true);
                if first {
                    on_first_skip();
                }
                Skip::Yes { first }
            }
            // The unattended period is "main"'s to report, so never `first`.
            Hold::Held { others, .. } => match others.get_mut(label) {
                Some(skipped) => {
                    *skipped = true;
                    Skip::Yes { first: false }
                }
                None => Skip::No,
            },
        }
    }

    /// Release the hold. Returns what the caller must do about "main".
    #[cfg(test)]
    pub fn release(&self) -> Release {
        self.release_then(|| {}).0
    }

    /// `release`, running `on_reveal` under the hold lock when it returns
    /// `RevealNow` (see `should_skip_reveal_then`). The labels are the other
    /// windows that are loaded and hidden: the caller shows them.
    fn release_then(&self, on_reveal: impl FnOnce()) -> (Release, Vec<String>) {
        let mut hold = self.lock();
        let was = std::mem::replace(&mut *hold, Hold::Released);
        match was {
            Hold::Released => (Release::NotHeld, Vec::new()),
            Hold::Held { reveal_skipped, others } => {
                let waiting = others.into_iter().filter_map(|(label, skipped)| skipped.then_some(label)).collect();
                if reveal_skipped {
                    on_reveal();
                    (Release::RevealNow, waiting)
                } else {
                    // "main" has not reached its first reveal yet; it now will,
                    // and will find the hold gone.
                    (Release::LoadWillReveal, waiting)
                }
            }
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum Skip {
    No,
    Yes { first: bool },
}

#[derive(Debug, PartialEq, Eq)]
pub enum Release {
    /// Nothing was held: open a window the ordinary way.
    NotHeld,
    /// "main" is loaded and hidden: show it.
    RevealNow,
    /// "main" is still loading: it will show itself.
    LoadWillReveal,
}

/// Hook for the reveal path. `true` = do not show this window.
pub fn hold_reveal(state: &Arc<AppState>, label: Option<&str>) -> bool {
    let skip = state.start_hidden.should_skip_reveal_then(label, || {
        tracing::info!(
            target: "startup-paint",
            "[start-hidden] login start: \"main\" loaded but held hidden until a window is requested"
        );
        record_attention(state, true);
    });
    matches!(skip, Skip::Yes { .. })
}

/// Release the hold if there is one, showing what it held that is ready.
/// Returns `true` when the caller's request was satisfied by that (so it must
/// not open another window).
pub fn release_for_request(state: &Arc<AppState>, why: &str) -> bool {
    let (main, others) = state.start_hidden.release_then(|| record_attention(state, false));
    // Before "main", so it ends up in front.
    for label in &others {
        crate::client::navigation::post_show_top_level_window(state, label);
    }
    match main {
        Release::NotHeld => false,
        Release::RevealNow => {
            tracing::info!(target: "startup-paint", why, "[start-hidden] revealing held \"main\"");
            crate::client::navigation::post_show_top_level_window(state, HELD_LABEL);
            true
        }
        Release::LoadWillReveal => {
            tracing::info!(target: "startup-paint", why, "[start-hidden] hold released before \"main\" finished loading");
            true
        }
    }
}

/// A request to focus `label`: when the hold keeps it hidden, the hold is
/// released. `true` when that is all there is to do ("main": its reveal focuses
/// it); any other window is shown by the release and focused by the caller.
pub fn release_for_focus(state: &Arc<AppState>, label: &str) -> bool {
    state.start_hidden.holds(label) && release_for_request(state, "focus_window") && label == HELD_LABEL
}

/// Report the start or end of the held (unattended) period to the host
/// reducer, which owns the attended/unattended flag. It moves
/// `background_unattended` and, on a crossing, `host_dispatch` records the
/// WS4 audit entry under `host_state`, like every other transition. Called
/// under the hold lock, so a skip and a release reach the reducer in the order
/// they happened. Lock order is hold → `host_state`; nothing takes the hold
/// while holding `host_state`.
fn record_attention(state: &Arc<AppState>, unattended: bool) {
    state.host_dispatch(crate::reducer::HostCommand::SetStartHiddenHeld { held: unattended });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_reopened_window_is_held_and_a_new_one_is_not() {
        let s = StartHidden::new(true);
        s.hold_if_reopened("window-reopened", Some("w-1"));
        // The srv window it replaces is not always known.
        s.hold_if_reopened("window-reopened-unknown", Some(""));
        s.hold_if_reopened("window-new", None);
        assert!(s.holds("window-reopened") && s.holds("window-reopened-unknown"));
        assert!(!s.holds("window-new"));
    }

    #[test]
    fn not_held_changes_nothing() {
        let s = StartHidden::new(false);
        assert_eq!(s.should_skip_reveal(Some("main")), Skip::No);
        assert_eq!(s.release(), Release::NotHeld);
    }

    #[test]
    fn only_main_is_held() {
        let s = StartHidden::new(true);
        assert_eq!(s.should_skip_reveal(Some("window-abc")), Skip::No);
        assert_eq!(s.should_skip_reveal(None), Skip::No);
        assert_eq!(s.should_skip_reveal(Some("main")), Skip::Yes { first: true });
        // A retry of the same reveal is skipped too, but is not a new period.
        assert_eq!(s.should_skip_reveal(Some("main")), Skip::Yes { first: false });
    }

    #[test]
    fn a_window_built_while_holding_is_held_and_handed_back_at_the_release() {
        let s = StartHidden::new(true);
        s.hold_also("window-restored");
        s.hold_also("window-still-loading");
        assert!(s.holds("window-restored"));
        assert_eq!(s.should_skip_reveal(Some("window-restored")), Skip::Yes { first: false });
        let _ = s.should_skip_reveal(Some("main"));

        let (main, others) = s.release_then(|| {});

        assert_eq!(main, Release::RevealNow);
        // The one still loading shows itself, as "main" would.
        assert_eq!(others, ["window-restored"]);
        assert_eq!(s.should_skip_reveal(Some("window-still-loading")), Skip::No);
        assert!(!s.is_holding() && !s.holds("window-restored"));
    }

    #[test]
    fn after_the_release_nothing_new_is_held() {
        let s = StartHidden::new(false);
        s.hold_also("window-a");
        assert!(!s.holds("window-a") && !s.is_holding());
        assert_eq!(s.should_skip_reveal(Some("window-a")), Skip::No);
    }

    #[test]
    fn a_request_after_main_loaded_reveals_it_once() {
        let s = StartHidden::new(true);
        let _ = s.should_skip_reveal(Some("main"));
        assert_eq!(s.release(), Release::RevealNow);
        // The next request is an ordinary new window.
        assert_eq!(s.release(), Release::NotHeld);
        assert_eq!(s.should_skip_reveal(Some("main")), Skip::No);
    }

    #[test]
    fn a_request_before_main_loaded_lets_the_load_reveal_it() {
        let s = StartHidden::new(true);
        assert_eq!(s.release(), Release::LoadWillReveal);
        assert_eq!(s.should_skip_reveal(Some("main")), Skip::No, "the load path shows it normally");
    }

    /// ReAgent P1 on #3854: a release racing the load path's first reveal must
    /// end with exactly one of them showing "main", never neither.
    #[test]
    fn a_release_racing_the_load_path_always_shows_main_exactly_once() {
        for _ in 0..2000 {
            let s = std::sync::Arc::new(StartHidden::new(true));
            let barrier = std::sync::Arc::new(std::sync::Barrier::new(2));
            let (s1, b1) = (s.clone(), barrier.clone());
            let load = std::thread::spawn(move || {
                b1.wait();
                s1.should_skip_reveal(Some("main"))
            });
            barrier.wait();
            let release = s.release();
            let skip = load.join().unwrap();
            let load_shows = skip == Skip::No;
            let release_shows = release == Release::RevealNow;
            assert!(load_shows ^ release_shows, "skip={skip:?} release={release:?}");
        }
    }
}
