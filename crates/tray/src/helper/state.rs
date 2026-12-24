// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! State shared by the Headless helper's tray host, status poller and action loop.

use std::sync::mpsc;
use std::sync::{Condvar, Mutex};
use std::time::{Duration, Instant};

use crate::{MenuEntry, Tooltip, TrayHandle};

use super::args::HelperArgs;
use super::auth::{Health, UpdateStatus};
use super::menu::{self, MenuView, Status, UpdateLine};

/// Polls missed before a running server is marked Not answering, and before the helper exits.
const NOT_ANSWERING_AFTER: u32 = 2;
const EXIT_AFTER: u32 = 4;
/// Polls missed before a server that never answered at startup ends the helper (30 s).
const STARTUP_EXIT_AFTER: u32 = 6;
/// An update status poll that was already in flight when Restart to update was clicked can still
/// show the staged `ready` state: do not release the updating state for this short grace period
/// unless the poll itself saw `waiting`/`restarting`.
const UPDATE_CLICK_GRACE: Duration = Duration::from_secs(2);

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
    update: UpdateStatus,
    /// Set when Restart to update was clicked (the server accepted it, or its request is in flight):
    /// the menu shows the updating line and disables a second update and Stop.
    updating: Option<String>,
    /// When the click happened, so a status poll from before the click cannot release `updating`
    /// before the server has had a moment to start the restart.
    updating_since: Option<Instant>,
    /// Whether the status poll has confirmed the restart is waiting (or restarting) so a later
    /// `ready` (a cancelled or failed restart) releases the updating state at once.
    update_waiting_seen: bool,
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
                update: UpdateStatus::default(),
                updating: None,
                updating_since: None,
                update_waiting_seen: false,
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

    fn update_line(st: &State) -> UpdateLine {
        match &st.updating {
            Some(version) => UpdateLine::Updating { version: version.clone() },
            None => UpdateLine::from_status(&st.update),
        }
    }

    pub fn menu_entries(&self) -> Vec<MenuEntry> {
        let st = self.state.lock().unwrap_or_else(|e| e.into_inner());
        let update = Self::update_line(&st);
        menu::menu(&MenuView {
            version: &self.args.version,
            channel: &self.args.channel,
            status: &st.status,
            update: &update,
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

    /// One update-status poll's answer: update the update line and say whether it changed. A failed
    /// request keeps the last answer (the health poll is what marks the server Not answering).
    pub fn apply_update_status(&self, result: Result<UpdateStatus, String>) -> bool {
        let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
        let old = Self::update_line(&st);
        if let Ok(status) = result {
            let waiting = status.updating_version().map(str::to_string);
            if let Some(version) = st.updating.clone() {
                if waiting.as_deref() == Some(version.as_str()) {
                    st.update_waiting_seen = true;
                } else {
                    // The restart was cancelled, or failed before a poll saw it waiting: release
                    // updating once the poll has confirmed waiting, after the click grace, or at
                    // once when the poll carries a ready-with-error result (never a pre-click one).
                    let error = status
                        .download
                        .as_ref()
                        .filter(|d| d.state == "ready" && d.version == version)
                        .and_then(|d| d.error.clone());
                    let grace_over = st.updating_since.map_or(true, |t| t.elapsed() >= UPDATE_CLICK_GRACE);
                    if st.update_waiting_seen || grace_over || error.is_some() {
                        st.updating = None;
                        st.updating_since = None;
                        st.update_waiting_seen = false;
                        if let Some(error) = error {
                            st.notice = Some(error);
                        }
                    }
                }
            }
            st.update = status;
        }
        Self::update_line(&st) != old
    }

    /// Claim the staged **Restart to update to v*y*** action and return the version to install.
    /// `None` unless the menu currently offers it, the server is running, and no stop or update is under way.
    pub fn begin_update(&self) -> Option<String> {
        let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
        if st.stopping || st.updating.is_some() || !st.status.is_running() {
            return None;
        }
        let UpdateLine::Ready { version } = UpdateLine::from_status(&st.update) else {
            return None;
        };
        st.updating = Some(version.clone());
        st.updating_since = Some(Instant::now());
        st.update_waiting_seen = false;
        st.notice = None;
        Some(version)
    }

    /// The server refused the update restart (or the request failed): show the reason and keep the icon.
    pub fn update_failed(&self, notice: String) {
        let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
        st.updating = None;
        st.updating_since = None;
        st.update_waiting_seen = false;
        st.notice = Some(notice);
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

    /// Claim the Stop action: `false` while not running, already stopping, or an update restart is under way.
    pub fn begin_stop(&self) -> bool {
        let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
        if st.stopping || st.updating.is_some() || !st.status.is_running() {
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
    use crate::helper::menu::{CANCEL_SIGNIN, CONFIRM_SIGNIN, OPEN_BROWSER, RESTART_UPDATE, STOP_HEADLESS};
    use crate::helper::args::{HelperArgs, DEFAULT_CHANNEL};
    use crate::helper::auth::UpdateDownload;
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

    fn update_status(download: Option<(&str, &str)>, can_download: bool) -> UpdateStatus {
        UpdateStatus {
            state: "available".into(),
            latest: Some("0.60.89".into()),
            can_download,
            download_blocked: None,
            download: download.map(|(version, state)| UpdateDownload {
                version: version.into(),
                state: state.into(),
                error: None,
            }),
        }
    }

    fn labels(entries: &[MenuEntry]) -> Vec<String> {
        entries
            .iter()
            .filter_map(|e| match e {
                MenuEntry::Item { label, .. } => Some(label.clone()),
                MenuEntry::Submenu { label, .. } => Some(label.clone()),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn the_update_line_follows_the_status_poll_and_only_a_staged_release_offers_restart() {
        let shared = Shared::new(args());
        shared.apply_health(Ok(Health { status: "ok".into(), working: 0 }));
        assert!(!shared.apply_update_status(Ok(UpdateStatus::default())));
        assert!(!shared.menu_entries().iter().any(|e| matches!(e, MenuEntry::Item { id, .. } if id == RESTART_UPDATE)));

        assert!(shared.apply_update_status(Ok(update_status(None, true))));
        assert!(labels(&shared.menu_entries()).contains(&"Update available: v0.60.89".to_string()));

        assert!(shared.apply_update_status(Ok(update_status(Some(("0.60.89", "ready")), true))));
        assert!(enabled(&shared.menu_entries(), RESTART_UPDATE));
        assert_eq!(shared.begin_update().as_deref(), Some("0.60.89"));
        assert!(shared.begin_update().is_none(), "one update at a time");
        let m = shared.menu_entries();
        assert!(labels(&m).contains(&"Updating to v0.60.89 — waiting for agents".to_string()));
        assert!(!enabled(&m, STOP_HEADLESS), "Stop is disabled while the restart waits");
        assert!(!shared.begin_stop());
        // The status poll confirms the restart is waiting; a later ready (cancelled from the page)
        // offers the staged restart again.
        assert!(!shared.apply_update_status(Ok(update_status(Some(("0.60.89", "waiting")), true))));
        assert!(shared.begin_update().is_none(), "still updating");
        assert!(shared.apply_update_status(Ok(update_status(Some(("0.60.89", "ready")), true))));
        assert!(enabled(&shared.menu_entries(), RESTART_UPDATE));
        assert!(enabled(&shared.menu_entries(), STOP_HEADLESS));
    }

    #[test]
    fn a_failed_update_request_clears_the_updating_state_and_shows_the_reason() {
        let shared = Shared::new(args());
        shared.apply_health(Ok(Health { status: "ok".into(), working: 0 }));
        shared.apply_update_status(Ok(update_status(Some(("0.60.89", "ready")), true)));
        assert_eq!(shared.begin_update().as_deref(), Some("0.60.89"));
        shared.update_failed("this install can't upgrade itself here".into());
        let m = shared.menu_entries();
        assert!(labels(&m).contains(&"this install can\'t upgrade itself here".to_string()));
        assert!(enabled(&m, RESTART_UPDATE));
        assert!(enabled(&m, STOP_HEADLESS));
    }

    #[test]
    fn a_pre_click_ready_poll_does_not_release_updating_during_the_grace() {
        let shared = Shared::new(args());
        shared.apply_health(Ok(Health { status: "ok".into(), working: 0 }));
        shared.apply_update_status(Ok(update_status(Some(("0.60.89", "ready")), true)));
        assert_eq!(shared.begin_update().as_deref(), Some("0.60.89"));
        // A poll that was in flight before the click still says ready.
        assert!(!shared.apply_update_status(Ok(update_status(Some(("0.60.89", "ready")), true))));
        let m = shared.menu_entries();
        assert!(labels(&m).contains(&"Updating to v0.60.89 — waiting for agents".to_string()));
        assert!(!enabled(&m, STOP_HEADLESS));
        // After the grace, a ready status releases updating and offers the staged restart again.
        {
            let mut st = shared.state.lock().unwrap();
            st.updating_since = Some(Instant::now() - Duration::from_secs(10));
        }
        assert!(shared.apply_update_status(Ok(update_status(Some(("0.60.89", "ready")), true))));
        let m = shared.menu_entries();
        assert!(enabled(&m, RESTART_UPDATE));
        assert!(enabled(&m, STOP_HEADLESS));
    }

    #[test]
    fn an_immediate_failed_restart_releases_updating_and_shows_the_download_error() {
        let shared = Shared::new(args());
        shared.apply_health(Ok(Health { status: "ok".into(), working: 0 }));
        shared.apply_update_status(Ok(update_status(Some(("0.60.89", "ready")), true)));
        assert_eq!(shared.begin_update().as_deref(), Some("0.60.89"));
        let mut failed = update_status(Some(("0.60.89", "ready")), true);
        failed.download.as_mut().unwrap().error = Some("The upgrade to 0.60.89 didn't start: disk full".into());
        // A ready-with-error answer is never a pre-click poll: it releases updating at once.
        assert!(shared.apply_update_status(Ok(failed)));
        let m = shared.menu_entries();
        assert!(labels(&m).contains(&"The upgrade to 0.60.89 didn't start: disk full".to_string()));
        assert!(enabled(&m, RESTART_UPDATE));
        assert!(enabled(&m, STOP_HEADLESS));
    }

    #[test]
    fn a_blocked_install_never_offers_restart_and_a_failed_update_status_keeps_the_last_line() {
        let shared = Shared::new(args());
        shared.apply_health(Ok(Health { status: "ok".into(), working: 0 }));
        shared.apply_update_status(Ok(UpdateStatus {
            state: "available".into(),
            latest: Some("0.60.89".into()),
            can_download: false,
            download_blocked: Some("it runs as a Windows service".into()),
            download: None,
        }));
        assert!(labels(&shared.menu_entries()).contains(&"Update available: v0.60.89 — run `agentmux update`".to_string()));
        assert!(shared.begin_update().is_none());
        assert!(!shared.apply_update_status(Err("gone".into())));
        assert!(labels(&shared.menu_entries()).contains(&"Update available: v0.60.89 — run `agentmux update`".to_string()));
    }
}
