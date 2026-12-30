// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! A close that comes from the OS asks the window's own page first.
//!
//! Alt+F4, the taskbar's Close and a window manager's close reach the host without passing the
//! page, so they skipped what the window's own close button does first: the warning that the
//! close stops agents that are working (`frontend/app/window/window-close.ts`). Such a close is
//! now held back and the page is told (`window-close-requested`). The page closes the window the
//! way its button does, warning first when it would, and that close comes back as the
//! `close_window` command.
//!
//! Nothing closes a window on a timer: a page that is only slow would lose what it holds unsaved. A
//! page that is hung or not listening is closed by asking again: after a close [`FORCE_AFTER`] or
//! more past a request it never answered, the host makes the close itself, the `close_window` way.
//! A page the host knows is gone ([`page_gone`]: its renderer died and a crash page shows) is not
//! asked at all, so the crash page's own Quit and Close work the first time.
//!
//! A floating pane's window is asked too, for what it holds unsaved.
//!
//! Every close the host itself decided on marks the window first ([`approve`]):
//! `ui_tasks::post_close_window`, and `close_window_by_label`, which closes a floating pane with a
//! raw `WM_CLOSE`. A marked window is never asked. So the page's own close, a quit and a merge all
//! pass, and only a close nobody decided on is asked about.
//!
//! macOS is left as it was: its windows have no OS close of their own (the buttons are the page's),
//! and what reaches the host there is the app quitting, which is not a window's question.

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, LazyLock};
use std::time::{Duration, Instant};

use cef::*;
use parking_lot::Mutex;

use crate::state::AppState;

/// The event the window's page gets, with `{ seq }`.
pub(crate) const EVENT: &str = "window-close-requested";

/// How long a request must have gone unanswered (`close_request_seen`) before another close goes on without asking.
const FORCE_AFTER: Duration = Duration::from_secs(5);

/// How long an unanswered request counts. After it, the next close is asked about as a first one.
const UNANSWERED_FOR: Duration = Duration::from_secs(30);

/// How long a close the host decided on stays decided. The close's own steps run within a few
/// seconds. A host label can be used again (a pool window promoted again, `main` reopened from
/// the tray), and that window's close is a new question: [`page_registered`] ends the decision
/// when the new window's page comes up, and this is the limit for one that never does.
const APPROVAL: Duration = Duration::from_secs(30);

/// What to do with a close the OS asked for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum OsClose {
    /// Hold it back: the page was asked, or the host makes this close itself.
    Ask,
    /// Let it go on as before.
    Proceed,
}

/// Whether a close the OS asked for is put to the page. Only a user's window can be asked (`main`,
/// `window-*` and a floating pane's `floating-*`), only once its page is up (`page_ready`: it registered its srv window), never
/// during a quit, and never when the host already decided the close.
pub(crate) fn decide(label: &str, page_ready: bool, quitting: bool, approved: bool) -> OsClose {
    let users_window = label == "main" || label.starts_with("window-") || is_floating(label);
    if users_window && page_ready && !quitting && !approved {
        OsClose::Ask
    } else {
        OsClose::Proceed
    }
}

fn is_floating(label: &str) -> bool {
    label.starts_with("floating-")
}

/// The closes decided on, and the requests the page has not answered yet.
#[derive(Default)]
struct Asks {
    approved: HashMap<String, Instant>,
    /// Label to the newest request not yet answered, and when the first of those was made.
    waiting: HashMap<String, (u64, Instant)>,
    last_seq: u64,
    /// Labels whose app page is gone and has not registered again.
    gone: HashSet<String>,
}

impl Asks {
    fn approve(&mut self, label: &str, now: Instant) {
        self.approved.retain(|_, at| now.duration_since(*at) < APPROVAL);
        self.approved.insert(label.to_string(), now);
        self.waiting.remove(label);
    }

    fn is_approved(&self, label: &str, now: Instant) -> bool {
        self.approved.get(label).is_some_and(|at| now.duration_since(*at) < APPROVAL)
    }

    /// A new request for `label`. None when the page is gone, or has left one unanswered for [`FORCE_AFTER`] and the
    /// person has asked again: that close is to be made, and is decided (CEF asks `can_close` more than once for one
    /// close).
    fn ask(&mut self, label: &str, now: Instant) -> Option<u64> {
        if self.gone.contains(label) {
            self.approve(label, now);
            return None;
        }
        let earlier = self.waiting.get(label).map(|(_, since)| *since);
        let since = earlier.filter(|since| now.duration_since(*since) < UNANSWERED_FOR).unwrap_or(now);
        if now.duration_since(since) >= FORCE_AFTER {
            self.approve(label, now);
            return None;
        }
        self.last_seq += 1;
        self.waiting.insert(label.to_string(), (self.last_seq, since));
        Some(self.last_seq)
    }

    /// The page got request `seq`. Any answer shows it is alive, so an older one ends the wait too.
    fn seen(&mut self, label: &str, seq: u64) -> bool {
        if self.waiting.get(label).is_some_and(|(newest, _)| seq <= *newest) {
            self.waiting.remove(label);
            return true;
        }
        false
    }

    fn forget(&mut self, label: &str) {
        self.approved.remove(label);
        self.waiting.remove(label);
        self.gone.remove(label);
    }
}

static ASKS: LazyLock<Mutex<Asks>> = LazyLock::new(|| Mutex::new(Asks::default()));

/// The host decided to close `label`: its close is not asked about.
pub(crate) fn approve(label: &str) {
    ASKS.lock().approve(label, Instant::now());
}

/// The renderer of `label`'s window died: until its app page registers again there is nothing to ask.
pub(crate) fn page_gone(label: &str) {
    ASKS.lock().gone.insert(label.to_string());
}

/// The window is gone: its label starts again.
pub(crate) fn forget(label: &str) {
    ASKS.lock().forget(label);
}

/// The page of `label` registered srv window `window_id` (`register_backend_window`). A window id
/// the label did not have is a new window under it: a pool window closed and promoted again keeps
/// its label and its native window, so nothing else says the one before is gone. What was decided
/// for that one says nothing about this one. A page registering the id it has (it does so twice
/// while it loads, and again after a reload) changes nothing.
pub(crate) fn page_registered(state: &AppState, label: &str, window_id: &str) {
    tracing::info!(label = %label, window_id = %window_id, "[window] registered backend window ID");
    // Back, whether or not it is the same window as before (a reload keeps its id).
    ASKS.lock().gone.remove(label);
    if is_new_window(state.backend_window_id(label).as_deref(), window_id) {
        forget(label);
    }
}

fn is_new_window(had: Option<&str>, registers: &str) -> bool {
    had != Some(registers)
}

/// For a close of `label` that came from the OS, on the UI thread. On `Ask` the caller holds the
/// close back: the page has been told, and closes the window itself; or it never answered, and the
/// close is posted ([`ForcedCloseTask`]).
pub(crate) fn os_close(state: &Arc<AppState>, made_with: &str) -> OsClose {
    if cfg!(target_os = "macos") {
        return OsClose::Proceed;
    }
    // A window's own callbacks know the label it was made with; a warm pool floater's page is known by its new one.
    let label = &crate::commands::pane_pool::current_label(made_with);
    let approved = ASKS.lock().is_approved(label, Instant::now());
    let page_ready = state.backend_window_id(label).is_some();
    if decide(label, page_ready, state.is_quitting(), approved) == OsClose::Proceed {
        return OsClose::Proceed;
    }
    let asked = ASKS.lock().ask(label, Instant::now());
    let Some(seq) = asked else {
        tracing::warn!("[close-ask] the page of {label} is gone or did not answer: closing it");
        // Held back and posted: a close let through `can_close` from here would never be reported to the launcher.
        let mut task = ForcedCloseTask::new(state.clone(), label.to_string());
        post_task(ThreadId::UI, Some(&mut task));
        return OsClose::Ask;
    };
    if !crate::events::emit_event_to_window(state, label, EVENT, &serde_json::json!({ "seq": seq })) {
        ASKS.lock().seen(label, seq);
        return OsClose::Proceed;
    }
    tracing::info!("[close-ask] an OS close of {label} is held back: its page is asked (#{seq})");
    OsClose::Ask
}

/// `close_request_seen` from the page: `{ label, seq }`. Its close, if it makes one, comes as `close_window`,
/// or as `close_window_by_label` from a floating pane.
pub(crate) fn seen(args: &serde_json::Value) -> serde_json::Value {
    let label = args.get("label").and_then(|v| v.as_str()).unwrap_or("main");
    let seq = args.get("seq").and_then(|v| v.as_u64()).unwrap_or(0);
    serde_json::json!(ASKS.lock().seen(label, seq))
}

// The close of a page that never answered, made as `close_window` makes it: the launcher is told the window closed
// (unsaid, AgentMux is started again as if it had gone by itself) and the browser is torn down.
wrap_task! {
    struct ForcedCloseTask {
        state: Arc<AppState>,
        label: String,
    }

    impl Task {
        fn execute(&self) {
            let args = serde_json::json!({ "label": self.label });
            // A floating pane closes by its label: `close_window`'s task does not fit its window.
            let _ = if is_floating(&self.label) {
                tell_srv_closed(&self.state, &self.label);
                super::close_window_by_label(&self.state, &args)
            } else {
                super::close_window(&self.state, &args)
            };
        }
    }
}

/// A floating pane's srv window is normally removed once its browser has closed. That of a page that never answers may
/// not finish closing, and the pane would then be back at the next start and still count as open, so srv is told here.
fn tell_srv_closed(state: &Arc<AppState>, label: &str) {
    let Some(window_id) = state.backend_window_id(label) else { return };
    let web_endpoint = state.backend_endpoints.lock().web_endpoint.clone();
    let stays = state.stays_running_after_close();
    let label = label.to_string();
    crate::launcher_ipc::report_panes_reaped(label.clone());
    std::thread::spawn(move || {
        crate::client::backend_close_window(&web_endpoint, &window_id, stays);
        // Forgotten, so a browser that does finish closing does not ask srv a second time.
        crate::launcher_ipc::report_backend_window_id_unregistered(label);
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_users_window_with_its_page_up_is_asked_and_never_in_a_quit_or_a_decided_close() {
        assert_eq!(decide("main", true, false, false), OsClose::Ask);
        assert_eq!(decide("window-9f8e7d", true, false, false), OsClose::Ask);
        // The page has not registered (still loading, the pool, the "install broken" page).
        assert_eq!(decide("window-pool-abc123", false, false, false), OsClose::Proceed);
        // A quit closes every window: nothing to ask.
        assert_eq!(decide("main", true, true, false), OsClose::Proceed);
        // The page, or the host, already decided.
        assert_eq!(decide("main", true, false, true), OsClose::Proceed);
        // Not a user's window.
        assert_eq!(decide("browser-pane-1", true, false, false), OsClose::Proceed);
    }

    #[test]
    fn a_floating_pane_is_asked_once_its_page_is_up() {
        assert_eq!(decide("floating-9f8e7d", true, false, false), OsClose::Ask);
        // Still warm in the pool: no page of the user's is up.
        assert_eq!(decide("floating-pool-abc123", false, false, false), OsClose::Proceed);
        assert_eq!(decide("floating-9f8e7d", true, false, true), OsClose::Proceed);
    }

    #[test]
    fn a_decided_close_stays_decided_for_a_while_and_then_the_label_is_asked_about_again() {
        let mut asks = Asks::default();
        let t0 = Instant::now();
        assert!(!asks.is_approved("main", t0));
        asks.approve("main", t0);
        assert!(asks.is_approved("main", t0 + Duration::from_secs(5)));
        assert!(!asks.is_approved("main", t0 + APPROVAL));
        assert!(!asks.is_approved("window-a", t0));
        asks.approve("window-a", t0);
        asks.forget("window-a");
        assert!(!asks.is_approved("window-a", t0));
    }

    #[test]
    fn a_label_used_again_for_another_window_starts_undecided() {
        // A pool window closed and promoted again within the limit: same label, a new srv window.
        assert!(is_new_window(Some("w1"), "w2"));
        assert!(is_new_window(None, "w1"));
        // The page's second registration while it loads, or after a reload onto its own row.
        assert!(!is_new_window(Some("w1"), "w1"));
        let mut asks = Asks::default();
        let t0 = Instant::now();
        asks.approve("window-pool-1", t0);
        asks.forget("window-pool-1");
        assert!(!asks.is_approved("window-pool-1", t0 + Duration::from_secs(1)));
    }

    #[test]
    fn an_unanswered_close_goes_on_only_when_asked_for_again_later() {
        let mut asks = Asks::default();
        let t0 = Instant::now();
        let first = asks.ask("main", t0).expect("asked");
        // Pressed again at once, or while a busy page has not got to it: asked, never closed.
        let second = asks.ask("main", t0 + Duration::from_secs(1)).expect("asked");
        assert_ne!(first, second);
        assert!(!asks.is_approved("main", t0 + Duration::from_secs(1)));
        // Still unanswered, counted from the first request: this close goes on, and stays decided.
        assert_eq!(asks.ask("main", t0 + FORCE_AFTER), None);
        assert!(asks.is_approved("main", t0 + FORCE_AFTER));
        // So the close the host then makes is not asked about, and is not handed on a second time.
        assert_eq!(decide("main", true, false, asks.is_approved("main", t0 + FORCE_AFTER)), OsClose::Proceed);
    }

    /// A crash page has no listener, so a close it was asked about would never be answered.
    #[test]
    fn a_window_whose_page_is_gone_is_closed_at_the_first_request() {
        let mut asks = Asks::default();
        let t0 = Instant::now();
        asks.gone.insert("main".to_string());
        assert_eq!(asks.ask("main", t0), None);
        assert!(asks.is_approved("main", t0));
        // Another window, and this label's next one, are asked as usual.
        assert!(asks.ask("window-a", t0).is_some());
        asks.forget("main");
        assert!(asks.ask("main", t0).is_some());
    }

    #[test]
    fn an_answered_or_forgotten_request_never_lets_a_later_close_through() {
        let mut asks = Asks::default();
        let t0 = Instant::now();
        // A late answer to the older of two requests shows the page is alive.
        let first = asks.ask("main", t0).expect("asked");
        asks.ask("main", t0 + Duration::from_secs(2)).expect("asked");
        assert!(asks.seen("main", first));
        assert!(asks.ask("main", t0 + FORCE_AFTER * 2).is_some());
        // A request lost long ago (a reload) is not held against the page.
        assert!(asks.ask("window-a", t0).is_some());
        assert!(asks.ask("window-a", t0 + UNANSWERED_FOR).is_some());
        // A decided close ends the wait too.
        let third = asks.ask("window-b", t0).expect("asked");
        asks.approve("window-b", t0);
        assert!(!asks.seen("window-b", third));
    }
}
