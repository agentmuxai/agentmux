// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! State shared by the Headless helper's tray host, status poller and action loop.

use std::sync::mpsc;
use std::sync::{Condvar, Mutex};
use std::time::Duration;

use crate::{MenuEntry, Tooltip, TrayHandle};

use super::args::HelperArgs;
use super::auth::Health;
use super::menu::{self, MenuView, Status};

/// Polls missed before a running server is marked Not answering, and before the helper exits.
const NOT_ANSWERING_AFTER: u32 = 2;
const EXIT_AFTER: u32 = 4;
/// Polls missed before a server that never answered at startup ends the helper (30 s).
const STARTUP_EXIT_AFTER: u32 = 6;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PollOutcome {
    Continue,
    Exit,
}

/// The person's answer to the pending browser sign-in confirmation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Choice {
    Confirm,
    Cancel,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pending {
    pub code: String,
    pub phrase: String,
}

struct State {
    status: Status,
    pending: Option<Pending>,
    notice: Option<String>,
    signin_in_progress: bool,
    answer_tx: Option<mpsc::Sender<Choice>>,
    stopping: bool,
    missed: u32,
}

pub struct Shared {
    pub args: HelperArgs,
    state: Mutex<State>,
    refresh: Mutex<Option<TrayHandle>>,
    exited: Mutex<bool>,
    exit_signal: Condvar,
}

impl Shared {
    pub fn new(args: HelperArgs) -> Shared {
        Shared {
            args,
            state: Mutex::new(State {
                status: Status::Starting,
                pending: None,
                notice: None,
                signin_in_progress: false,
                answer_tx: None,
                stopping: false,
                missed: 0,
            }),
            refresh: Mutex::new(None),
            exited: Mutex::new(false),
            exit_signal: Condvar::new(),
        }
    }

    pub fn attach_handle(&self, handle: TrayHandle) {
        *self.refresh.lock().unwrap_or_else(|e| e.into_inner()) = Some(handle);
    }

    pub fn refresh(&self) {
        let handle = self.refresh.lock().unwrap_or_else(|e| e.into_inner()).clone();
        if let Some(handle) = handle {
            handle.refresh();
        }
    }

    /// Remove the tray icon before the helper process exits.
    pub fn shutdown_tray(&self) {
        let handle = self.refresh.lock().unwrap_or_else(|e| e.into_inner()).clone();
        if let Some(handle) = handle {
            handle.shutdown();
        }
    }

    pub fn menu_entries(&self) -> Vec<MenuEntry> {
        let st = self.state.lock().unwrap_or_else(|e| e.into_inner());
        menu::menu(&MenuView {
            version: &self.args.version,
            channel: &self.args.channel,
            status: &st.status,
            pending_phrase: st.pending.as_ref().map(|p| p.phrase.as_str()),
            signin_in_progress: st.signin_in_progress,
            notice: st.notice.as_deref(),
        })
    }

    pub fn tooltip(&self) -> Tooltip {
        menu::tooltip(&self.args.version, &self.args.channel)
    }

    pub fn is_running(&self) -> bool {
        self.state.lock().unwrap_or_else(|e| e.into_inner()).status.is_running()
    }

    /// One status poll's answer: update the status line and say whether the helper should exit.
    /// Returns `(outcome, whether the visible status changed)`.
    pub fn apply_health(&self, result: Result<Health, String>) -> (PollOutcome, bool) {
        let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
        let old = st.status.clone();
        let outcome = match result {
            Ok(health) => {
                st.missed = 0;
                st.status = Status::Running { working: health.working, degraded: health.degraded() };
                PollOutcome::Continue
            }
            Err(_) => {
                st.missed += 1;
                let exit = match &st.status {
                    Status::Starting => st.missed >= STARTUP_EXIT_AFTER,
                    Status::Running { .. } | Status::NotAnswering => st.missed >= EXIT_AFTER,
                };
                if !matches!(st.status, Status::Starting) && st.missed >= NOT_ANSWERING_AFTER {
                    st.status = Status::NotAnswering;
                }
                if exit {
                    PollOutcome::Exit
                } else {
                    PollOutcome::Continue
                }
            }
        };
        (outcome, st.status != old)
    }

    /// Claim the one sign-in attempt. `false` while not running, another attempt is live, or a
    /// confirmation is already waiting.
    pub fn begin_signin(&self) -> bool {
        let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
        if !st.status.is_running() || st.signin_in_progress || st.pending.is_some() || st.stopping {
            return false;
        }
        st.signin_in_progress = true;
        st.notice = None;
        true
    }

    /// Show the check phrase and wait for Confirm/Cancel.
    pub fn show_phrase(&self, code: &str, phrase: &str, tx: mpsc::Sender<Choice>) {
        let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
        st.signin_in_progress = false;
        st.answer_tx = Some(tx);
        st.pending = Some(Pending { code: code.to_string(), phrase: phrase.to_string() });
    }

    pub fn choice_sender(&self) -> Option<mpsc::Sender<Choice>> {
        self.state.lock().unwrap_or_else(|e| e.into_inner()).answer_tx.clone()
    }

    /// End the sign-in attempt: no pending rows, with an optional notice.
    pub fn finish_signin(&self, notice: Option<String>) {
        let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
        st.signin_in_progress = false;
        st.pending = None;
        st.answer_tx = None;
        st.notice = notice;
    }

    /// Claim the Stop action: `false` while not running or already stopping.
    pub fn begin_stop(&self) -> bool {
        let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
        if st.stopping || !st.status.is_running() {
            return false;
        }
        st.stopping = true;
        st.notice = None;
        true
    }

    pub fn stop_failed(&self, notice: String) {
        let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
        st.stopping = false;
        st.notice = Some(notice);
    }

    pub fn pending(&self) -> Option<Pending> {
        self.state.lock().unwrap_or_else(|e| e.into_inner()).pending.clone()
    }

    pub fn request_exit(&self) {
        let mut exited = self.exited.lock().unwrap_or_else(|e| e.into_inner());
        *exited = true;
        self.exit_signal.notify_all();
    }

    pub fn is_exiting(&self) -> bool {
        *self.exited.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn wait_for_exit(&self) {
        let mut exited = self.exited.lock().unwrap_or_else(|e| e.into_inner());
        while !*exited {
            exited = self.exit_signal.wait(exited).unwrap_or_else(|e| e.into_inner());
        }
    }

    /// Wait up to `limit` for exit; `true` when exit was requested.
    pub fn wait_for_exit_timeout(&self, limit: Duration) -> bool {
        let exited = self.exited.lock().unwrap_or_else(|e| e.into_inner());
        if *exited {
            return true;
        }
        let (exited, _) = self.exit_signal.wait_timeout(exited, limit).unwrap_or_else(|e| e.into_inner());
        *exited
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::helper::menu::{CANCEL_SIGNIN, CONFIRM_SIGNIN, OPEN_BROWSER, STOP_HEADLESS};
    use crate::helper::args::{HelperArgs, DEFAULT_CHANNEL};
    use crate::MenuEntry;
    use std::path::PathBuf;

    fn args() -> HelperArgs {
        HelperArgs {
            port: 7380,
            key_file: PathBuf::from("/k"),
            channel: DEFAULT_CHANNEL.into(),
            home: PathBuf::from("/h"),
            version: "1.2.3".into(),
            login_start: false,
        }
    }

    fn enabled(entries: &[MenuEntry], id: &str) -> bool {
        entries
            .iter()
            .find_map(|e| match e {
                MenuEntry::Item { id: i, enabled, .. } if i == id => Some(*enabled),
                _ => None,
            })
            .unwrap_or(false)
    }

    #[test]
    fn running_health_shows_the_working_count_and_degraded_suffix() {
        let shared = Shared::new(args());
        let (outcome, changed) = shared.apply_health(Ok(Health { status: "ok".into(), working: 2 }));
        assert_eq!((outcome, changed), (PollOutcome::Continue, true));
        let labels: Vec<String> = shared.menu_entries().into_iter().filter_map(|e| match e { MenuEntry::Item { label, .. } => Some(label), _ => None }).collect();
        assert!(labels.contains(&"Running — 2 agents working".to_string()), "{labels:?}");
        let (_, changed) = shared.apply_health(Ok(Health { status: "degraded".into(), working: 2 }));
        assert!(changed);
        let labels: Vec<String> = shared.menu_entries().into_iter().filter_map(|e| match e { MenuEntry::Item { label, .. } => Some(label), _ => None }).collect();
        assert!(labels.contains(&"Running — 2 agents working (degraded)".to_string()), "{labels:?}");
    }

    #[test]
    fn missed_polls_grace_then_not_answering_then_exit() {
        let shared = Shared::new(args());
        shared.apply_health(Ok(Health { status: "ok".into(), working: 0 }));
        assert_eq!(shared.apply_health(Err("x".into())), (PollOutcome::Continue, false), "first miss is grace");
        assert_eq!(shared.apply_health(Err("x".into())), (PollOutcome::Continue, true), "second miss marks Not answering");
        let labels: Vec<String> = shared.menu_entries().into_iter().filter_map(|e| match e { MenuEntry::Item { label, .. } => Some(label), _ => None }).collect();
        assert!(labels.contains(&"Not answering".to_string()), "{labels:?}");
        assert_eq!(shared.apply_health(Err("x".into())).0, PollOutcome::Continue);
        assert_eq!(shared.apply_health(Err("x".into())).0, PollOutcome::Exit);
    }

    #[test]
    fn a_server_that_never_answers_ends_the_helper_after_the_startup_grace() {
        let shared = Shared::new(args());
        for _ in 0..5 {
            assert_eq!(shared.apply_health(Err("x".into())).0, PollOutcome::Continue);
        }
        assert_eq!(shared.apply_health(Err("x".into())).0, PollOutcome::Exit);
    }

    #[test]
    fn one_sign_in_at_a_time_and_confirm_cancel_rows_only_while_a_phrase_waits() {
        let shared = Shared::new(args());
        assert!(!shared.begin_signin(), "not running yet");
        shared.apply_health(Ok(Health { status: "ok".into(), working: 0 }));
        assert!(shared.begin_signin());
        assert!(!shared.begin_signin(), "an attempt is in progress");
        let m = shared.menu_entries();
        assert!(!enabled(&m, OPEN_BROWSER));
        assert!(!m.iter().any(|e| matches!(e, MenuEntry::Item { id, .. } if id == CONFIRM_SIGNIN || id == CANCEL_SIGNIN)));
        let (tx, rx) = mpsc::channel();
        shared.show_phrase("code", "kela-mivo", tx);
        let m = shared.menu_entries();
        assert!(m.iter().any(|e| matches!(e, MenuEntry::Item { id, label, .. } if id == CONFIRM_SIGNIN && label == "Confirm browser sign-in: kela-mivo")));
        assert!(enabled(&m, CANCEL_SIGNIN));
        assert!(!enabled(&m, OPEN_BROWSER));
        shared.choice_sender().unwrap().send(Choice::Confirm).unwrap();
        assert_eq!(rx.recv_timeout(Duration::from_secs(1)).unwrap(), Choice::Confirm);
        shared.finish_signin(None);
        let m = shared.menu_entries();
        assert!(enabled(&m, OPEN_BROWSER));
        assert!(!m.iter().any(|e| matches!(e, MenuEntry::Item { id, .. } if id == CONFIRM_SIGNIN || id == CANCEL_SIGNIN)));
    }

    #[test]
    fn stop_is_claimed_once_and_can_fail_back_to_running() {
        let shared = Shared::new(args());
        assert!(!shared.begin_stop(), "not running");
        shared.apply_health(Ok(Health { status: "ok".into(), working: 0 }));
        assert!(shared.begin_stop());
        assert!(!shared.begin_stop());
        shared.stop_failed("Could not stop AgentMux Headless.".into());
        let m = shared.menu_entries();
        assert!(enabled(&m, STOP_HEADLESS));
    }

    #[test]
    fn exit_is_seen_by_one_and_waiting_threads() {
        let shared = Shared::new(args());
        assert!(!shared.wait_for_exit_timeout(Duration::from_millis(5)));
        shared.request_exit();
        assert!(shared.is_exiting());
        assert!(shared.wait_for_exit_timeout(Duration::from_millis(5)));
    }
}
